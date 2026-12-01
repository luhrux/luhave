//! The engine: one display capture shared by all encoder lanes, the instant-replay buffer
//! and manual recordings.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Instant;

use luhave_capture::{CaptureOptions, D3dDevice, DisplayCapture, Monitor};
use luhave_media::Backend;
use luhave_media::mux::{Mp4Muxer, MuxLayout};
use luhave_settings::RecordingProfile;
use serde::Serialize;

use crate::lane::{Lane, LaneConfig, StatsSnapshot, lock};
use crate::ring::ReplayRing;
use crate::sinks::{FileSink, RingSink, SharedRing};
use crate::{EngineError, Result};

pub struct RecordingSpec {
    pub output: PathBuf,
    pub profile: RecordingProfile,
    /// Resolved encoder backend (see `ProbeReport::resolve`). Never substituted here.
    pub backend: Backend,
}

pub struct ReplaySpec {
    pub profile: RecordingProfile,
    pub backend: Backend,
    /// Seconds kept in memory (and saved by default).
    pub duration_secs: u32,
    /// Hard memory cap for the buffer.
    pub max_memory_bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordingSummary {
    pub output: PathBuf,
    pub encoder: &'static str,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_secs: f64,
    /// Whether the recording shared the replay buffer's encoder (no extra encoding work).
    pub shared_encoder: bool,
    pub captured_frames: u64,
    /// Frames written to the file.
    pub encoded_frames: u64,
    pub repeated_frames: u64,
    pub superseded_frames: u64,
    pub dropped_pool_exhausted: u64,
    pub skipped_ticks: u64,
    pub convert_errors: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayStatus {
    pub active: bool,
    pub target_secs: u32,
    pub buffered_secs: f64,
    pub buffered_bytes: usize,
    pub max_bytes: usize,
    pub encoder: Option<&'static str>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplaySaved {
    pub output: PathBuf,
    pub duration_secs: f64,
    pub frames: u64,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub encoder: &'static str,
}

struct ReplayState {
    lane: Arc<Lane>,
    ring: SharedRing,
    sink_id: u64,
    target_secs: u32,
    max_bytes: usize,
}

struct RecordingState {
    lane: Arc<Lane>,
    sink_id: u64,
    output: PathBuf,
    started: Instant,
    stats_at_start: StatsSnapshot,
    shared: bool,
}

#[derive(Default)]
struct Inner {
    device: Option<D3dDevice>,
    capture: Option<DisplayCapture>,
    display: (u32, u32),
    replay: Option<ReplayState>,
    recording: Option<RecordingState>,
}

/// Thread-safe facade; all methods may be called from any thread.
#[derive(Default)]
pub struct Engine {
    inner: Mutex<Inner>,
    /// Lanes fed by the capture callback.
    lanes: Arc<RwLock<Vec<Arc<Lane>>>>,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start the shared capture if needed; returns the device and display size.
    fn ensure_capture(&self, inner: &mut Inner) -> Result<(D3dDevice, (u32, u32))> {
        if let (Some(d), Some(_)) = (&inner.device, &inner.capture) {
            return Ok((d.clone(), inner.display));
        }
        let device = D3dDevice::new()?;
        let monitor = Monitor::primary();
        let display = monitor.capture_size()?;
        let lanes = self.lanes.clone();
        let capture = DisplayCapture::start(
            &device,
            monitor,
            CaptureOptions {
                capture_cursor: true,
                min_update_interval_100ns: None,
            },
            move |tex, _time| {
                let lanes = lanes.read().unwrap_or_else(|e| e.into_inner());
                for lane in lanes.iter() {
                    lane.on_frame(tex);
                }
            },
        )?;
        inner.device = Some(device.clone());
        inner.capture = Some(capture);
        inner.display = display;
        Ok((device, display))
    }

    fn add_lane(&self, inner: &mut Inner, config: LaneConfig) -> Result<Arc<Lane>> {
        let (device, display) = self.ensure_capture(inner)?;
        let lane = Lane::start(&device, display, config)?;
        self.lanes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .push(lane.clone());
        Ok(lane)
    }

    /// Stop and remove a lane if neither replay nor recording uses it any more; stop the
    /// capture when no lanes remain.
    fn release_lane(&self, inner: &mut Inner, lane: &Arc<Lane>) -> Result<()> {
        let in_use = inner
            .replay
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(&r.lane, lane))
            || inner
                .recording
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&r.lane, lane));
        if in_use {
            return Ok(());
        }
        self.lanes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|l| !Arc::ptr_eq(l, lane));
        let result = lane.stop();
        if self
            .lanes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
        {
            inner.capture = None; // stops WGC
            inner.device = None;
        }
        result
    }

    // ---------------------------------------------------------------- instant replay

    pub fn start_replay(&self, spec: ReplaySpec) -> Result<()> {
        let mut inner = lock(&self.inner);
        if inner.replay.is_some() {
            return Err(EngineError::Invalid(
                "instant replay is already running".into(),
            ));
        }
        let config = LaneConfig {
            video: spec.profile.video.clone(),
            backend: spec.backend,
        };
        // Share the recording's lane if it encodes exactly the same way.
        let lane = match inner.recording.as_ref().filter(|r| r.lane.config == config) {
            Some(r) => r.lane.clone(),
            None => self.add_lane(&mut inner, config)?,
        };
        let ring: SharedRing = Arc::new(Mutex::new(ReplayRing::new(
            lane.stream.units_per_sec(),
            f64::from(spec.duration_secs),
            spec.max_memory_bytes,
        )));
        let sink_id = lane.with_sinks(|s| s.add(Box::new(RingSink(ring.clone()))));
        tracing::info!(
            secs = spec.duration_secs,
            max_mb = spec.max_memory_bytes / 1_048_576,
            encoder = lane.encoder_name,
            "instant replay started"
        );
        inner.replay = Some(ReplayState {
            lane,
            ring,
            sink_id,
            target_secs: spec.duration_secs,
            max_bytes: spec.max_memory_bytes,
        });
        Ok(())
    }

    pub fn stop_replay(&self) -> Result<()> {
        let mut inner = lock(&self.inner);
        let Some(r) = inner.replay.take() else {
            return Ok(());
        };
        let detach = r.lane.detach(r.sink_id).map(|_| ());
        let release = self.release_lane(&mut inner, &r.lane);
        tracing::info!("instant replay stopped");
        detach.and(release)
    }

    pub fn replay_status(&self) -> ReplayStatus {
        let inner = lock(&self.inner);
        match &inner.replay {
            Some(r) => {
                let ring = lock(&r.ring);
                ReplayStatus {
                    active: true,
                    target_secs: r.target_secs,
                    buffered_secs: ring.buffered_secs(),
                    buffered_bytes: ring.bytes(),
                    max_bytes: r.max_bytes,
                    encoder: Some(r.lane.encoder_name),
                    width: r.lane.out_size.0,
                    height: r.lane.out_size.1,
                    fps: r.lane.fps,
                }
            }
            None => ReplayStatus {
                active: false,
                target_secs: 0,
                buffered_secs: 0.0,
                buffered_bytes: 0,
                max_bytes: 0,
                encoder: None,
                width: 0,
                height: 0,
                fps: 0,
            },
        }
    }

    /// Save the last `secs` seconds (or everything buffered, if less) to `output`.
    /// Returns immediately; the file is written on its own thread, so capture continues and
    /// several saves can run at once.
    pub fn save_replay(
        &self,
        secs: f64,
        output: PathBuf,
    ) -> Result<JoinHandle<Result<ReplaySaved>>> {
        let (snapshot, stream, lane) = {
            let inner = lock(&self.inner);
            let r = inner
                .replay
                .as_ref()
                .ok_or_else(|| EngineError::Invalid("instant replay is not running".into()))?;
            let snapshot = lock(&r.ring).snapshot(secs);
            (snapshot, r.lane.stream.clone(), r.lane.clone())
        };
        if snapshot.is_empty() {
            return Err(EngineError::Invalid(
                "the replay buffer is still empty; try again in a moment".into(),
            ));
        }
        let (width, height, fps, encoder) = (
            lane.out_size.0,
            lane.out_size.1,
            lane.fps,
            lane.encoder_name,
        );
        drop(lane);
        std::thread::Builder::new()
            .name("luhave-replay-save".into())
            .spawn(move || -> Result<ReplaySaved> {
                let started = Instant::now();
                if let Some(dir) = output.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| EngineError::Invalid(format!("cannot create {}: {e}", dir.display())))?;
                }
                let mut mux = Mp4Muxer::create(&output, &stream, MuxLayout::Faststart)?;
                for p in &snapshot {
                    mux.write(p)?;
                }
                let stats = mux.finish()?;
                let first = snapshot.first().map_or(0, |p| p.pts());
                let last = snapshot.iter().map(|p| p.pts()).max().unwrap_or(first);
                let units = stream.units_per_sec().max(1) as f64;
                let saved = ReplaySaved {
                    output,
                    duration_secs: (last - first + 1) as f64 / units,
                    frames: snapshot.len() as u64,
                    bytes: stats.bytes,
                    width,
                    height,
                    fps,
                    encoder,
                };
                tracing::info!(file = %saved.output.display(), secs = saved.duration_secs, ms = started.elapsed().as_millis() as u64, "replay saved");
                Ok(saved)
            })
            .map_err(|e| EngineError::Internal(format!("spawning replay saver: {e}")))
    }

    // ---------------------------------------------------------------- manual recording

    pub fn start_recording(&self, spec: RecordingSpec) -> Result<()> {
        let mut inner = lock(&self.inner);
        if inner.recording.is_some() {
            return Err(EngineError::Invalid(
                "a recording is already running".into(),
            ));
        }
        if let Some(dir) = spec.output.parent() {
            std::fs::create_dir_all(dir).map_err(|e| {
                EngineError::Invalid(format!("cannot create {}: {e}", dir.display()))
            })?;
        }
        let config = LaneConfig {
            video: spec.profile.video.clone(),
            backend: spec.backend,
        };
        let shared = inner
            .replay
            .as_ref()
            .filter(|r| r.lane.config == config)
            .map(|r| (r.lane.clone(), r.ring.clone()));
        let (lane, sink_id, is_shared) = match shared {
            Some((lane, ring)) => {
                // Same encoder as the replay buffer: attach to it and start from the most
                // recent keyframe already encoded, so no extra encoder session is needed.
                let mut sink = FileSink::create(spec.output.clone(), &lane.stream)?;
                let id = lane.with_sinks(|sinks| -> Result<u64> {
                    use crate::sinks::Sink;
                    for p in lock(&ring).since_last_keyframe() {
                        sink.packet(&p)?;
                    }
                    Ok(sinks.add(Box::new(sink)))
                })?;
                (lane, id, true)
            }
            None => {
                let lane = self.add_lane(&mut inner, config)?;
                let sink = match FileSink::create(spec.output.clone(), &lane.stream) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = self.release_lane(&mut inner, &lane);
                        return Err(e);
                    }
                };
                let id = lane.with_sinks(|s| s.add(Box::new(sink)));
                (lane, id, false)
            }
        };
        tracing::info!(output = %spec.output.display(), encoder = lane.encoder_name, shared = is_shared, "recording started");
        inner.recording = Some(RecordingState {
            stats_at_start: lane.stats.snapshot(),
            lane,
            sink_id,
            output: spec.output,
            started: Instant::now(),
            shared: is_shared,
        });
        Ok(())
    }

    pub fn is_recording(&self) -> bool {
        lock(&self.inner).recording.is_some()
    }

    pub fn stop_recording(&self) -> Result<RecordingSummary> {
        let mut inner = lock(&self.inner);
        let rec = inner
            .recording
            .take()
            .ok_or_else(|| EngineError::Invalid("nothing is recording".into()))?;
        let duration = rec.started.elapsed();
        let stats = rec.lane.stats.snapshot().since(rec.stats_at_start);
        let end = rec.lane.detach(rec.sink_id);
        let release = self.release_lane(&mut inner, &rec.lane);
        let end = end?;
        release?;
        let summary = RecordingSummary {
            output: rec.output,
            encoder: rec.lane.encoder_name,
            width: rec.lane.out_size.0,
            height: rec.lane.out_size.1,
            fps: rec.lane.fps,
            duration_secs: duration.as_secs_f64(),
            shared_encoder: rec.shared,
            captured_frames: stats.captured,
            encoded_frames: end.packets,
            repeated_frames: stats.repeated,
            superseded_frames: stats.superseded,
            dropped_pool_exhausted: stats.pool_exhausted,
            skipped_ticks: stats.skipped_ticks,
            convert_errors: stats.convert_errors,
            bytes: end.bytes,
        };
        tracing::info!(?summary, "recording stopped");
        Ok(summary)
    }

    /// Stop everything (finalising an active recording). Used on shutdown.
    pub fn shutdown(&self) -> Option<Result<RecordingSummary>> {
        let summary = self.is_recording().then(|| self.stop_recording());
        if let Err(e) = self.stop_replay() {
            tracing::error!(error = %e, "stopping replay");
        }
        summary
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
