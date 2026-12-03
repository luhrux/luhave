//! An encoder lane: conversion into its own frame pool (on the GPU if possible),
//! constant-frame-rate pacing, one encoder, and any number of packet sinks.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use luhave_capture::windows_wgc::{Readback, Texture, placement, texture_size};
use luhave_capture::{Converter, D3dDevice};
use luhave_core::clock::Clock;
use luhave_media::Backend;
use luhave_media::cpu_convert::{CpuConverter, Placement};
use luhave_media::hw::{
    EncodedPacket, FramePool, HwFrame, StreamParams, VideoEncoder, VideoEncoderSettings,
};
use luhave_settings::{Resolution, VideoSettings};

use crate::packet::{StreamKey, TimedPacket};
use crate::sinks::{SharedSink, lock_sink};
use crate::{EngineError, Result};

/// Frames a lane may hold at once (latest + repeated + in-flight), on top of the frames
/// the encoder keeps for lookahead and B-frames.
const MAX_IN_FLIGHT: u32 = 16;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Everything that determines the encoded output. Two consumers with equal configs can
/// share one lane (one encoder session).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LaneConfig {
    pub video: VideoSettings,
    pub backend: Backend,
}

#[derive(Debug, Default)]
pub(crate) struct LaneStats {
    pub captured: AtomicU64,
    pub superseded: AtomicU64,
    pub pool_exhausted: AtomicU64,
    pub convert_errors: AtomicU64,
    pub encoded: AtomicU64,
    pub repeated: AtomicU64,
    pub skipped_ticks: AtomicU64,
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct StatsSnapshot {
    pub captured: u64,
    pub superseded: u64,
    pub pool_exhausted: u64,
    pub convert_errors: u64,
    pub encoded: u64,
    pub repeated: u64,
    pub skipped_ticks: u64,
}

impl LaneStats {
    pub fn snapshot(&self) -> StatsSnapshot {
        let l = |a: &AtomicU64| a.load(Ordering::Relaxed);
        StatsSnapshot {
            captured: l(&self.captured),
            superseded: l(&self.superseded),
            pool_exhausted: l(&self.pool_exhausted),
            convert_errors: l(&self.convert_errors),
            encoded: l(&self.encoded),
            repeated: l(&self.repeated),
            skipped_ticks: l(&self.skipped_ticks),
        }
    }
}

impl StatsSnapshot {
    pub fn plus(self, other: StatsSnapshot) -> StatsSnapshot {
        StatsSnapshot {
            captured: self.captured + other.captured,
            superseded: self.superseded + other.superseded,
            pool_exhausted: self.pool_exhausted + other.pool_exhausted,
            convert_errors: self.convert_errors + other.convert_errors,
            encoded: self.encoded + other.encoded,
            repeated: self.repeated + other.repeated,
            skipped_ticks: self.skipped_ticks + other.skipped_ticks,
        }
    }

    pub fn since(self, earlier: StatsSnapshot) -> StatsSnapshot {
        StatsSnapshot {
            captured: self.captured - earlier.captured,
            superseded: self.superseded - earlier.superseded,
            pool_exhausted: self.pool_exhausted - earlier.pool_exhausted,
            convert_errors: self.convert_errors - earlier.convert_errors,
            encoded: self.encoded - earlier.encoded,
            repeated: self.repeated - earlier.repeated,
            skipped_ticks: self.skipped_ticks - earlier.skipped_ticks,
        }
    }
}

/// Sinks attached to a producer (video lane or audio output). The owner of a sink (the
/// engine) finishes it; producers only deliver.
#[derive(Default)]
pub(crate) struct Sinks {
    next_id: u64,
    list: Vec<(u64, SharedSink)>,
}

impl Sinks {
    pub fn add(&mut self, sink: SharedSink) -> u64 {
        self.next_id += 1;
        self.list.push((self.next_id, sink));
        self.next_id
    }

    pub fn remove(&mut self, id: u64) {
        self.list.retain(|(i, _)| *i != id);
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn deliver(&self, p: &Arc<TimedPacket>) {
        for (_, s) in &self.list {
            lock_sink(s).packet(p);
        }
    }
}

/// Scales a captured picture to the output size and converts its colours.
enum Convert {
    Gpu(Converter),
    Processor {
        converter: CpuConverter,
        /// Reused for every picture.
        copy: Option<Readback>,
    },
}

impl Convert {
    fn new(device: &D3dDevice, input: (u32, u32), output: (u32, u32), fps: u32) -> Result<Self> {
        if device.has_video() {
            return Ok(Self::Gpu(Converter::new(device, input, output, fps)?));
        }
        let (x, y, width, height) = placement(input, output);
        let place = Placement {
            x,
            y,
            width,
            height,
        };
        Ok(Self::Processor {
            converter: CpuConverter::new(input, output, place)?,
            copy: None,
        })
    }

    fn input_size(&self) -> (u32, u32) {
        match self {
            Self::Gpu(c) => c.input_size(),
            Self::Processor { converter, .. } => converter.input_size(),
        }
    }

    fn convert(&mut self, device: &D3dDevice, tex: &Texture, out: &HwFrame) -> Result<()> {
        match self {
            // SAFETY: out is a live render-target surface on the same device (lanes on a device
            // with video functions use GPU frames), and outlives the call.
            Self::Gpu(c) => Ok(unsafe { c.convert(tex, out.texture(), out.slice()) }?),
            Self::Processor { converter, copy } => {
                let copy = match copy {
                    Some(c) => {
                        c.update(device, tex)?;
                        c
                    }
                    None => copy.insert(Readback::start(device, tex)?),
                };
                Ok(copy.read(device, |px, stride| converter.convert(px, stride, out))??)
            }
        }
    }
}

pub(crate) struct Lane {
    pub config: LaneConfig,
    pub out_size: (u32, u32),
    pub fps: u32,
    pub encoder_name: &'static str,
    pub stream: Arc<StreamParams>,
    pub stats: LaneStats,
    clock: Clock,
    device: D3dDevice,
    frames: FramePool,
    converter: Mutex<Option<Convert>>,
    latest: Mutex<Option<HwFrame>>,
    sinks: Mutex<Sinks>,
    stop: AtomicBool,
    want_keyframe: AtomicBool,
    pacer: Mutex<Option<JoinHandle<Result<()>>>>,
}

impl Lane {
    pub fn start(
        device: &D3dDevice,
        display: (u32, u32),
        config: LaneConfig,
        clock: Clock,
    ) -> Result<Arc<Lane>> {
        let v = &config.video;
        let fps = v.fps;
        if fps == 0 || fps > 1000 {
            return Err(EngineError::Invalid(format!("invalid frame rate {fps}")));
        }
        let out_size = match v.resolution {
            Resolution::Native => (display.0 & !1, display.1 & !1),
            Resolution::Fixed { width, height } => (width, height),
        };
        let held = luhave_media::setup::lookahead_frames(config.backend, &v.advanced)
            + u32::from(v.advanced.b_frames.unwrap_or(3));
        let max_in_flight = MAX_IN_FLIGHT + held;
        let frames = if device.has_video() {
            // SAFETY: owned device reference; the device is multithread-protected.
            unsafe {
                FramePool::new(
                    device.new_raw_device_ref(),
                    device.vendor_id(),
                    out_size.0,
                    out_size.1,
                    max_in_flight,
                )
            }
        } else {
            FramePool::in_memory(out_size.0, out_size.1, max_in_flight)
        }?;
        let encoder = VideoEncoder::new(
            &VideoEncoderSettings {
                codec: v.codec,
                backend: config.backend,
                fps,
                rate_control: v.rate_control,
                keyframe_interval_ms: v.keyframe_interval_ms,
                advanced: v.advanced.clone(),
            },
            &frames,
        )?;
        let stream = Arc::new(encoder.stream_params()?);
        let converter = Convert::new(device, display, out_size, fps)?;
        let lane = Arc::new(Lane {
            encoder_name: encoder.name(),
            config,
            out_size,
            fps,
            stream,
            stats: LaneStats::default(),
            clock,
            device: device.clone(),
            frames,
            converter: Mutex::new(Some(converter)),
            latest: Mutex::new(None),
            sinks: Mutex::new(Sinks::default()),
            stop: AtomicBool::new(false),
            want_keyframe: AtomicBool::new(false),
            pacer: Mutex::new(None),
        });
        let pacer_lane = lane.clone();
        let handle = std::thread::Builder::new()
            .name("luhave-pacer".into())
            .spawn(move || pacer_lane.pace(encoder))
            .map_err(|e| EngineError::Internal(format!("spawning pacer: {e}")))?;
        *lock(&lane.pacer) = Some(handle);
        tracing::info!(
            encoder = lane.encoder_name,
            width = out_size.0,
            height = out_size.1,
            fps,
            "encoder lane started"
        );
        Ok(lane)
    }

    /// Capture callback: convert the new screen frame into a fresh surface and make it the
    /// latest frame. Never blocks on the encoder.
    pub fn on_frame(&self, tex: &Texture) {
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        self.stats.captured.fetch_add(1, Ordering::Relaxed);
        let Ok(hw) = self.frames.get() else {
            self.stats.pool_exhausted.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let mut conv = lock(&self.converter);
        let input = texture_size(tex);
        if conv.as_ref().map(Convert::input_size) != Some(input) {
            *conv = match Convert::new(&self.device, input, self.out_size, self.fps) {
                Ok(c) => Some(c),
                Err(e) => {
                    self.stats.convert_errors.fetch_add(1, Ordering::Relaxed);
                    tracing::error!(error = %e, "cannot rebuild converter after size change");
                    None
                }
            };
        }
        let Some(c) = conv.as_mut() else { return };
        if let Err(e) = c.convert(&self.device, tex, &hw) {
            if self.stats.convert_errors.fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::error!(error = %e, "converting a picture failed");
            }
            return;
        }
        drop(conv);
        if lock(&self.latest).replace(hw).is_some() {
            self.stats.superseded.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Run `f` with the sink list locked (no packet is delivered meanwhile).
    pub fn with_sinks<R>(&self, f: impl FnOnce(&mut Sinks) -> R) -> R {
        f(&mut lock(&self.sinks))
    }

    /// Make the next encoded picture a keyframe.
    pub fn request_keyframe(&self) {
        self.want_keyframe.store(true, Ordering::SeqCst);
    }

    /// Stop delivering to a sink (the caller finishes it).
    pub fn detach(&self, id: u64) {
        lock(&self.sinks).remove(id);
    }

    /// Stop pacing and flush the encoder into the sinks that are still attached.
    pub fn stop(&self) -> Result<()> {
        self.stop.store(true, Ordering::SeqCst);
        let pacer = lock(&self.pacer).take();
        let result = match pacer {
            Some(h) => h
                .join()
                .map_err(|_| EngineError::Internal("pacer thread panicked".into()))?,
            None => Ok(()),
        };
        lock(&self.sinks).list.clear();
        result
    }

    fn pace(&self, mut encoder: VideoEncoder) -> Result<()> {
        let interval = Duration::from_secs_f64(1.0 / f64::from(self.fps));
        let start = Instant::now();
        let mut tick: u64 = 0;
        let mut first_tick: Option<u64> = None;
        let mut last: Option<HwFrame> = None;
        let mut packets = Vec::new();
        // Engine-clock time of video pts 0 (the first encoded tick).
        let mut origin_us = 0i64;

        while !self.stop.load(Ordering::Relaxed) {
            let deadline = start + interval.mul_f64(tick as f64);
            let now = Instant::now();
            if deadline > now {
                std::thread::sleep(deadline - now);
            } else if now - deadline > interval {
                let behind = ((now - start).as_secs_f64() / interval.as_secs_f64()) as u64;
                self.stats
                    .skipped_ticks
                    .fetch_add(behind.saturating_sub(tick), Ordering::Relaxed);
                tick = behind;
            }
            let fresh = lock(&self.latest).take();
            let frame = match fresh {
                Some(f) => {
                    last = f.new_ref();
                    Some(f)
                }
                None => last.as_ref().and_then(|l| {
                    self.stats.repeated.fetch_add(1, Ordering::Relaxed);
                    l.new_ref()
                }),
            };
            if let Some(frame) = frame {
                let first = *first_tick.get_or_insert_with(|| {
                    origin_us = self.clock.micros(start + interval.mul_f64(tick as f64));
                    tick
                });
                let key = self.want_keyframe.swap(false, Ordering::SeqCst);
                encoder.encode(Some(frame), (tick - first) as i64, key, &mut packets)?;
                self.stats.encoded.fetch_add(1, Ordering::Relaxed);
                self.deliver(&mut packets, origin_us);
            }
            tick += 1;
        }
        drop(last);
        encoder.encode(None, 0, false, &mut packets)?; // flush
        self.deliver(&mut packets, origin_us);
        Ok(())
    }

    fn deliver(&self, packets: &mut Vec<EncodedPacket>, origin_us: i64) {
        if packets.is_empty() {
            return;
        }
        let sinks = lock(&self.sinks);
        for pkt in packets.drain(..) {
            let t_us = origin_us + self.stream.to_micros(pkt.pts());
            sinks.deliver(&Arc::new(TimedPacket {
                key: StreamKey::Video,
                pkt,
                origin_us,
                t_us,
            }));
        }
    }
}
