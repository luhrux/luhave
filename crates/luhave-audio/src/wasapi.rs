//! WASAPI capture of an output device (loopback = everything it plays), a microphone or one
//! program, in shared mode, converted by Windows to 48 kHz float stereo.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use luhave_core::clock::Clock;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, EDataFlow, IAudioCaptureClient,
    IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eCapture, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::core::{HSTRING, PWSTR};

use crate::timeline::{RATE, SampleTimeline, sample_index};
use crate::{Device, SourceKind, SourceStatus, process};

const POLL: Duration = Duration::from_millis(10);
/// Shared-mode buffer: 200 ms (100 ns units).
const BUFFER_HNS: i64 = 2_000_000;

/// How often to look whether the default device or the game is another one now.
const CHECK: Duration = Duration::from_secs(1);

/// What to capture.
#[derive(Debug, Clone)]
pub enum Input {
    /// Everything played on an output device. `None` = the default one, also when that changes.
    System { device: Option<String> },
    /// A recording device. `None` = the default one, also when that changes.
    Microphone { device: Option<String> },
    /// The program with this process id, and what it started. Silence while the id is 0.
    Game { pid: Arc<AtomicU32> },
}

impl Input {
    pub fn kind(&self) -> SourceKind {
        match self {
            Self::System { .. } => SourceKind::SystemLoopback,
            Self::Microphone { .. } => SourceKind::Microphone,
            Self::Game { .. } => SourceKind::Game,
        }
    }

    fn device_chosen(&self) -> bool {
        match self {
            Self::System { device } | Self::Microphone { device } => device.is_some(),
            Self::Game { .. } => false,
        }
    }
}

/// COM for the current thread.
struct Com(bool);

impl Com {
    fn new() -> Self {
        // SAFETY: balanced in `drop` if it succeeded.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    // SAFETY: standard COM activation on a COM-initialised thread.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn id(device: &IMMDevice) -> windows::core::Result<String> {
    // SAFETY: valid device; the returned string is ours to free.
    unsafe {
        let s: PWSTR = device.GetId()?;
        let text = s.to_string();
        CoTaskMemFree(Some(s.0.cast()));
        text.map_err(Into::into)
    }
}

fn list(flow: EDataFlow) -> windows::core::Result<Vec<Device>> {
    let all = enumerator()?;
    // SAFETY: valid enumerator. Without any device there is no default one.
    let default = unsafe { all.GetDefaultAudioEndpoint(flow, eConsole) }
        .ok()
        .and_then(|d| id(&d).ok());
    let mut out = Vec::new();
    // SAFETY: valid collection, indices below its count.
    unsafe {
        let found = all.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        for i in 0..found.GetCount()? {
            let device = found.Item(i)?;
            let id = id(&device)?;
            let name = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|p| p.GetValue(&PKEY_Device_FriendlyName))
                .map(|v| v.to_string())
                .unwrap_or_default();
            out.push(Device {
                default: default.as_ref() == Some(&id),
                id,
                name,
            });
        }
    }
    Ok(out)
}

/// Connected output and recording devices.
pub fn devices() -> Result<(Vec<Device>, Vec<Device>), String> {
    let _com = Com::new();
    list(eRender)
        .and_then(|o| Ok((o, list(eCapture)?)))
        .map_err(|e| format!("Could not list the sound devices: {}", e.message()))
}

pub struct AudioSource {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AudioSource {
    /// Start capturing `input` into `timeline`. Errors (no device, device unplugged) are
    /// reported through `status`; the source keeps retrying until stopped.
    pub fn start(
        input: Input,
        clock: Clock,
        timeline: Arc<Mutex<SampleTimeline>>,
        status: Arc<Mutex<SourceStatus>>,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let handle = std::thread::Builder::new()
            .name(format!("luhave-audio-{}", input.kind().name()))
            .spawn(move || run(&input, clock, &timeline, &status, &thread_stop))?;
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
    input: &Input,
    clock: Clock,
    timeline: &Mutex<SampleTimeline>,
    status: &Mutex<SourceStatus>,
    stop: &AtomicBool,
) {
    let _com = Com::new();
    let kind = input.kind();
    while !stop.load(Ordering::Relaxed) {
        match capture(input, clock, timeline, status, stop) {
            Ok(()) => {} // stopped, or another device or game from now on
            Err(e) => {
                let msg = match kind {
                    SourceKind::Microphone if !input.device_chosen() && no_device(&e) => {
                        "No microphone found.".to_string()
                    }
                    SourceKind::SystemLoopback if !input.device_chosen() && no_device(&e) => {
                        "No speakers or headphones found.".to_string()
                    }
                    SourceKind::Game => format!(
                        "The game's sound cannot be recorded on its own ({}, {:#010x}). This needs \
                         Windows 10 version 2004 or newer.",
                        e.message(),
                        e.code().0 as u32
                    ),
                    _ if input.device_chosen() && (no_device(&e) || gone(&e)) => {
                        "The chosen device is not connected.".to_string()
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
}

/// The device was unplugged or turned off.
fn gone(e: &windows::core::Error) -> bool {
    e.code() == AUDCLNT_E_DEVICE_INVALIDATED
}

/// There is no such device, or no default one.
fn no_device(e: &windows::core::Error) -> bool {
    e.code().0 as u32 == 0x8007_0490
}

/// An opened input and how to tell that it is no longer the right one.
struct Opened {
    client: IAudioClient,
    changed: Box<dyn Fn() -> bool>,
}

/// `None` if there is nothing to capture right now.
fn open(input: &Input, status: &Mutex<SourceStatus>) -> windows::core::Result<Option<Opened>> {
    let (flow, wanted) = match input {
        Input::System { device } => (eRender, device),
        Input::Microphone { device } => (eCapture, device),
        Input::Game { pid } => {
            let (pid, now) = (pid.clone(), pid.load(Ordering::SeqCst));
            if now == 0 {
                set_status(status, SourceStatus::Waiting);
                return Ok(None);
            }
            return Ok(Some(Opened {
                client: process::client(now)?,
                changed: Box::new(move || pid.load(Ordering::SeqCst) != now),
            }));
        }
    };
    let all = enumerator()?;
    // SAFETY: valid enumerator.
    let device = unsafe {
        match wanted {
            Some(id) => all.GetDevice(&HSTRING::from(id.as_str()))?,
            None => all.GetDefaultAudioEndpoint(flow, eConsole)?,
        }
    };
    let changed: Box<dyn Fn() -> bool> = if wanted.is_some() {
        Box::new(|| false)
    } else {
        let now = id(&device)?;
        Box::new(move || {
            // SAFETY: valid enumerator.
            let default = unsafe { all.GetDefaultAudioEndpoint(flow, eConsole) };
            default.and_then(|d| id(&d)).is_ok_and(|d| d != now)
        })
    };
    // SAFETY: valid device.
    let client = unsafe { device.Activate(CLSCTX_ALL, None) };
    Ok(Some(Opened {
        client: client?,
        changed,
    }))
}

fn capture(
    input: &Input,
    clock: Clock,
    timeline: &Mutex<SampleTimeline>,
    status: &Mutex<SourceStatus>,
    stop: &AtomicBool,
) -> windows::core::Result<()> {
    let kind = input.kind();
    let Some(Opened { client, changed }) = open(input, status)? else {
        std::thread::sleep(Duration::from_millis(100));
        return Ok(());
    };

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
    if kind != SourceKind::Microphone {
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
    let mut checked = Instant::now();
    let result = (|| -> windows::core::Result<()> {
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(POLL);
            if checked.elapsed() > CHECK {
                checked = Instant::now();
                if changed() {
                    return Ok(());
                }
            }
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
