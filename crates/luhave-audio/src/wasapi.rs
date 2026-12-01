//! WASAPI capture of the default output device (loopback = everything the PC plays) and the
//! default microphone, in shared mode, converted by Windows to 48 kHz float stereo.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use luhave_core::clock::Clock;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient,
    IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    WAVEFORMATEXTENSIBLE_0, eCapture, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};

use crate::timeline::{RATE, SampleTimeline, sample_index};
use crate::{SourceKind, SourceStatus};

const POLL: Duration = Duration::from_millis(10);
/// Shared-mode buffer: 200 ms (100 ns units).
const BUFFER_HNS: i64 = 2_000_000;

pub struct AudioSource {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AudioSource {
    /// Start capturing `kind` into `timeline`. Errors (no device, device unplugged) are
    /// reported through `status`; the source keeps retrying until stopped.
    pub fn start(
        kind: SourceKind,
        clock: Clock,
        timeline: Arc<Mutex<SampleTimeline>>,
        status: Arc<Mutex<SourceStatus>>,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let handle = std::thread::Builder::new()
            .name(format!("luhave-audio-{}", kind.name()))
            .spawn(move || run(kind, clock, &timeline, &status, &thread_stop))?;
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for AudioSource {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn set_status(status: &Mutex<SourceStatus>, s: SourceStatus) {
    *status.lock().unwrap_or_else(|p| p.into_inner()) = s;
}

fn run(
    kind: SourceKind,
    clock: Clock,
    timeline: &Mutex<SampleTimeline>,
    status: &Mutex<SourceStatus>,
    stop: &AtomicBool,
) {
    // SAFETY: per-thread COM initialisation, balanced below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    while !stop.load(Ordering::Relaxed) {
        match capture(kind, clock, timeline, status, stop) {
            Ok(()) => break, // stopped
            Err(e) => {
                let msg = match kind {
                    SourceKind::Microphone if e.code().0 as u32 == 0x8007_0490 => {
                        "No microphone found.".to_string()
                    }
                    _ => format!("{} ({:#010x})", e.message(), e.code().0 as u32),
                };
                tracing::warn!(source = kind.name(), error = %msg, "audio capture error; retrying");
                set_status(status, SourceStatus::Error(msg));
                // Retry (device unplugged / default device changed / no device yet).
                for _ in 0..20 {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
    set_status(status, SourceStatus::Stopped);
    if com.is_ok() {
        // SAFETY: balances the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

fn capture(
    kind: SourceKind,
    clock: Clock,
    timeline: &Mutex<SampleTimeline>,
    status: &Mutex<SourceStatus>,
    stop: &AtomicBool,
) -> windows::core::Result<()> {
    // SAFETY: standard COM activation on a COM-initialised thread.
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let flow = match kind {
        SourceKind::SystemLoopback => eRender,
        SourceKind::Microphone => eCapture,
    };
    // SAFETY: valid enumerator.
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole)? };
    // SAFETY: valid device.
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };

    // 48 kHz, stereo, 32-bit float. WAVEFORMATEX is packed: build it by value.
    let format = WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: (std::mem::size_of::<WAVEFORMATEXTENSIBLE>()
                - std::mem::size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: 32,
        },
        dwChannelMask: 0x3, // SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT
        SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
    };
    let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    if kind == SourceKind::SystemLoopback {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }
    // SAFETY: `format` outlives the call; shared mode with automatic conversion.
    unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            BUFFER_HNS,
            0,
            &format.Format as *const WAVEFORMATEX,
            None,
        )?;
    }
    // SAFETY: initialised client.
    let capture: IAudioCaptureClient = unsafe { client.GetService()? };
    // SAFETY: initialised client.
    unsafe { client.Start()? };
    set_status(status, SourceStatus::Running);
    tracing::info!(source = kind.name(), "audio capture started");

    let (mut left, mut right) = (Vec::new(), Vec::new());
    let result = (|| -> windows::core::Result<()> {
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(POLL);
            // SAFETY: valid capture client; out-pointers are locals; buffer released below.
            unsafe {
                while capture.GetNextPacketSize()? > 0 {
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let (mut frames, mut bflags, mut qpc) = (0u32, 0u32, 0u64);
                    capture.GetBuffer(&mut data, &mut frames, &mut bflags, None, Some(&mut qpc))?;
                    let n = frames as usize;
                    left.clear();
                    right.clear();
                    if bflags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                        left.resize(n, 0.0);
                        right.resize(n, 0.0);
                    } else {
                        let samples = std::slice::from_raw_parts(data as *const f32, n * 2);
                        for f in samples.as_chunks::<2>().0 {
                            left.push(f[0]);
                            right.push(f[1]);
                        }
                    }
                    capture.ReleaseBuffer(frames)?;
                    let start = sample_index(clock.micros_from_qpc_100ns(qpc as i64));
                    timeline
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .write(start, &left, &right);
                }
            }
        }
        Ok(())
    })();
    // SAFETY: started client.
    let _ = unsafe { client.Stop() };
    result
}
