//! Manual recording of a display to a fragmented MP4 (Windows, hardware encoder).
//!
//! Threads:
//! - **WGC callback** (system thread pool): GPU-converts each new screen frame into a
//!   surface from the encoder pool and stores it as the "latest" frame. Never blocks; if
//!   the pool is exhausted the frame is dropped and counted.
//! - **pacer** (`luhave-pacer`): wakes every 1/fps, encodes the latest frame, or re-sends
//!   the previous one by reference when the screen did not change (constant frame rate).
//! - **muxer** (`luhave-muxer`): writes packets to disk. Bounded channel between pacer and
//!   muxer: if the disk stalls, the pacer waits; capture is unaffected.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use luhave_capture::{CaptureOptions, Converter, D3dDevice, DisplayCapture, Monitor};
use luhave_media::Backend;
use luhave_media::hw::{D3d11Frames, EncodedPacket, HwFrame, HwVideoEncoder, VideoEncoderSettings};
use luhave_media::mux::Mp4Muxer;
use luhave_settings::{RecordingProfile, Resolution};
use serde::Serialize;

use crate::{EngineError, Result};

/// GPU surfaces in the encoder pool: frames in flight in the encoder + latest + repeated.
const POOL_SIZE: u32 = 16;
/// Packets buffered between encoder and disk writer (~4 s at 60 fps, a few MB).
const PACKET_QUEUE: usize = 256;

pub struct RecordingSpec {
    pub output: PathBuf,
    pub profile: RecordingProfile,
    /// Resolved encoder backend (see `ProbeReport::resolve`). Never substituted here.
    pub backend: Backend,
    pub monitor: Monitor,
    pub capture_cursor: bool,
}

#[derive(Debug, Default)]
struct Stats {
    captured: AtomicU64,
    superseded: AtomicU64,
    pool_exhausted: AtomicU64,
    convert_errors: AtomicU64,
    encoded: AtomicU64,
    repeated: AtomicU64,
    skipped_ticks: AtomicU64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordingSummary {
    pub output: PathBuf,
    pub encoder: &'static str,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_secs: f64,
    /// Frames delivered by the OS capture.
    pub captured_frames: u64,
    /// Frames written to the file.
    pub encoded_frames: u64,
    /// Encoded frames that repeated the previous picture (screen unchanged).
    pub repeated_frames: u64,
    /// Captured frames replaced by a newer one before being encoded.
    pub superseded_frames: u64,
    /// Captured frames dropped because every encoder surface was busy.
    pub dropped_pool_exhausted: u64,
    /// Output ticks skipped because the encoder fell behind real time.
    pub skipped_ticks: u64,
    pub convert_errors: u64,
    pub bytes: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct Recorder {
    stop: Arc<AtomicBool>,
    capture: Option<DisplayCapture>,
    pacer: Option<JoinHandle<Result<()>>>,
    muxer: Option<JoinHandle<Result<u64>>>,
    stats: Arc<Stats>,
    started: Instant,
    output: PathBuf,
    encoder_name: &'static str,
    size: (u32, u32),
    fps: u32,
}

impl Recorder {
    pub fn start(spec: RecordingSpec) -> Result<Self> {
        let v = &spec.profile.video;
        let fps = v.fps;
        if fps == 0 || fps > 1000 {
            return Err(EngineError::Invalid(format!("invalid frame rate {fps}")));
        }
        let device = D3dDevice::new()?;
        let display = spec.monitor.capture_size()?;
        let out = match v.resolution {
            Resolution::Native => (display.0 & !1, display.1 & !1),
            Resolution::Fixed { width, height } => (width, height),
        };

        // SAFETY: new_raw_device_ref returns an owned reference; the device has
        // multithread protection enabled (D3dDevice::new).
        let frames = Arc::new(unsafe {
            D3d11Frames::new(device.new_raw_device_ref(), out.0, out.1, POOL_SIZE)
        }?);
        let mut encoder = HwVideoEncoder::new(
            &VideoEncoderSettings {
                codec: v.codec,
                backend: spec.backend,
                fps,
                rate_control: v.rate_control,
                keyframe_interval_ms: v.keyframe_interval_ms,
                advanced: v.advanced.clone(),
            },
            &frames,
        )?;
        if let Some(dir) = spec.output.parent() {
            std::fs::create_dir_all(dir).map_err(|e| {
                EngineError::Invalid(format!("cannot create {}: {e}", dir.display()))
            })?;
        }
        let muxer = Mp4Muxer::create(&spec.output, &encoder)?;
        let encoder_name = encoder.name();

        let stats = Arc::new(Stats::default());
        let stop = Arc::new(AtomicBool::new(false));
        let latest: Arc<Mutex<Option<HwFrame>>> = Arc::default();
        let converter = Arc::new(Mutex::new(Converter::new(&device, display, out, fps)?));

        // ---- muxer thread ----
        let (tx, rx) = sync_channel::<EncodedPacket>(PACKET_QUEUE);
        let muxer_handle = std::thread::Builder::new()
            .name("luhave-muxer".into())
            .spawn(move || -> Result<u64> {
                let mut muxer = muxer;
                for pkt in rx {
                    muxer.write(pkt)?;
                }
                Ok(muxer.finish()?.bytes)
            })
            .map_err(|e| EngineError::Internal(format!("spawning muxer: {e}")))?;

        // ---- pacer/encoder thread ----
        let pacer_handle = {
            let (stop, stats, latest) = (stop.clone(), stats.clone(), latest.clone());
            std::thread::Builder::new()
                .name("luhave-pacer".into())
                .spawn(move || pace(&mut encoder, fps, &stop, &stats, &latest, tx))
                .map_err(|e| EngineError::Internal(format!("spawning pacer: {e}")))?
        };

        // ---- capture ----
        let on_frame = {
            let (stats, latest, frames, converter, device) = (
                stats.clone(),
                latest.clone(),
                frames.clone(),
                converter.clone(),
                device.clone(),
            );
            move |tex: &luhave_capture::windows_wgc::Texture, _time: i64| {
                stats.captured.fetch_add(1, Ordering::Relaxed);
                let Ok(hw) = frames.get() else {
                    stats.pool_exhausted.fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let mut conv = lock(&converter);
                let input = luhave_capture::windows_wgc::texture_size(tex);
                if conv.input_size() != input {
                    match Converter::new(&device, input, conv.output_size(), fps) {
                        Ok(c) => *conv = c,
                        Err(e) => {
                            stats.convert_errors.fetch_add(1, Ordering::Relaxed);
                            tracing::error!(error = %e, "cannot rebuild converter after size change");
                            return;
                        }
                    }
                }
                // SAFETY: hw.texture() is a live pool texture on the same device, created with
                // D3D11_BIND_RENDER_TARGET; hw keeps it alive during the call.
                if let Err(e) = unsafe { conv.convert(tex, hw.texture(), hw.slice()) } {
                    if stats.convert_errors.fetch_add(1, Ordering::Relaxed) == 0 {
                        tracing::error!(error = %e, "GPU conversion failed");
                    }
                    return;
                }
                drop(conv);
                if lock(&latest).replace(hw).is_some() {
                    stats.superseded.fetch_add(1, Ordering::Relaxed);
                }
            }
        };
        let capture = DisplayCapture::start(
            &device,
            spec.monitor,
            CaptureOptions {
                capture_cursor: spec.capture_cursor,
                min_update_interval_100ns: Some(10_000_000 / i64::from(fps)),
            },
            on_frame,
        );
        let capture = match capture {
            Ok(c) => c,
            Err(e) => {
                stop.store(true, Ordering::SeqCst);
                let _ = pacer_handle.join();
                let _ = muxer_handle.join();
                return Err(e.into());
            }
        };
        tracing::info!(output = %spec.output.display(), encoder = encoder_name, width = out.0, height = out.1, fps, "recording started");

        Ok(Self {
            stop,
            capture: Some(capture),
            pacer: Some(pacer_handle),
            muxer: Some(muxer_handle),
            stats,
            started: Instant::now(),
            output: spec.output,
            encoder_name,
            size: out,
            fps,
        })
    }

    /// Stop capturing, flush the encoder and finalise the file.
    pub fn stop(mut self) -> Result<RecordingSummary> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> Result<RecordingSummary> {
        drop(self.capture.take()); // no more frames
        self.stop.store(true, Ordering::SeqCst);
        let duration = self.started.elapsed();
        let pacer = self.pacer.take().map(|h| h.join());
        let muxer = self.muxer.take().map(|h| h.join());
        let join_err = |what: &str| EngineError::Internal(format!("{what} thread panicked"));
        if let Some(r) = pacer {
            r.map_err(|_| join_err("pacer"))??;
        }
        let bytes = match muxer {
            Some(r) => r.map_err(|_| join_err("muxer"))??,
            None => 0,
        };
        let s = &self.stats;
        let summary = RecordingSummary {
            output: self.output.clone(),
            encoder: self.encoder_name,
            width: self.size.0,
            height: self.size.1,
            fps: self.fps,
            duration_secs: duration.as_secs_f64(),
            captured_frames: s.captured.load(Ordering::Relaxed),
            encoded_frames: s.encoded.load(Ordering::Relaxed),
            repeated_frames: s.repeated.load(Ordering::Relaxed),
            superseded_frames: s.superseded.load(Ordering::Relaxed),
            dropped_pool_exhausted: s.pool_exhausted.load(Ordering::Relaxed),
            skipped_ticks: s.skipped_ticks.load(Ordering::Relaxed),
            convert_errors: s.convert_errors.load(Ordering::Relaxed),
            bytes,
        };
        tracing::info!(?summary, "recording stopped");
        Ok(summary)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.pacer.is_some()
            && let Err(e) = self.shutdown()
        {
            tracing::error!(error = %e, "error while stopping recording");
        }
    }
}

/// Constant-frame-rate pacing loop.
fn pace(
    encoder: &mut HwVideoEncoder,
    fps: u32,
    stop: &AtomicBool,
    stats: &Stats,
    latest: &Mutex<Option<HwFrame>>,
    tx: SyncSender<EncodedPacket>,
) -> Result<()> {
    let interval = Duration::from_secs_f64(1.0 / f64::from(fps));
    let start = Instant::now();
    let mut tick: u64 = 0;
    let mut first_tick: Option<u64> = None;
    let mut last: Option<HwFrame> = None;
    let mut packets = Vec::new();
    let send = |packets: &mut Vec<EncodedPacket>| -> Result<()> {
        for p in packets.drain(..) {
            tx.send(p)
                .map_err(|_| EngineError::Internal("muxer stopped unexpectedly".into()))?;
        }
        Ok(())
    };

    while !stop.load(Ordering::Relaxed) {
        let deadline = start + interval.mul_f64(tick as f64);
        let now = Instant::now();
        if deadline > now {
            std::thread::sleep(deadline - now);
        } else if now - deadline > interval {
            // Fell behind (encoder or disk slower than real time): skip to the present.
            let behind = ((now - start).as_secs_f64() / interval.as_secs_f64()) as u64;
            stats
                .skipped_ticks
                .fetch_add(behind.saturating_sub(tick), Ordering::Relaxed);
            tick = behind;
        }

        let fresh = lock(latest).take();
        let frame = match fresh {
            Some(f) => {
                last = f.new_ref();
                Some(f)
            }
            None => last.as_ref().and_then(|l| {
                stats.repeated.fetch_add(1, Ordering::Relaxed);
                l.new_ref()
            }),
        };
        if let Some(frame) = frame {
            let first = *first_tick.get_or_insert(tick);
            encoder.encode(Some(frame), (tick - first) as i64, &mut packets)?;
            stats.encoded.fetch_add(1, Ordering::Relaxed);
            send(&mut packets)?;
        }
        tick += 1;
    }
    encoder.encode(None, 0, &mut packets)?; // flush
    send(&mut packets)?;
    Ok(())
}
