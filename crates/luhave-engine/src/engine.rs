//! The engine: one display capture and one audio pipeline shared by all consumers (the
//! instant-replay buffer and manual recordings).
//!
//! Lock order (never violated): engine `inner` → audio outputs → lane sinks → a sink →
//! the replay ring.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Instant;

use luhave_capture::{CaptureOptions, D3dDevice, DisplayCapture, Monitor};
use luhave_core::clock::Clock;
use luhave_media::Backend;
use luhave_media::mux::{Mp4Muxer, MuxLayout};
use luhave_media::packet::StreamParams;
use luhave_settings::{AudioCodec, RecordingProfile};
use serde::Serialize;

use crate::audio::{AudioPipeline, AudioSettings, AudioSourceStatus};
use crate::lane::{Lane, LaneConfig, StatsSnapshot, lock};
use crate::packet::StreamKey;
use crate::ring::ReplayRing;
use crate::sinks::{FileSink, RingSink, SharedRing, SharedSink, lock_sink, shared};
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
    pub audio_tracks: u32,
    pub captured_frames: u64,
    /// Video frames written to the file.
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
    pub audio_tracks: u32,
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
    pub audio_tracks: u32,
}

/// A consumer attached to the video lane and (optionally) the audio pipeline.
struct Attachment {
    lane: Arc<Lane>,
    lane_sink: u64,
    audio_sink: Option<u64>,
    sink: SharedSink,
    streams: Vec<(StreamKey, Arc<StreamParams>)>,
}

struct ReplayState {
    att: Attachment,
    ring: SharedRing,
    target_secs: u32,
    max_bytes: usize,
}

struct RecordingState {
    att: Attachment,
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
    audio: Option<AudioPipeline>,
    replay: Option<ReplayState>,
    recording: Option<RecordingState>,
}

/// Thread-safe facade; all methods may be called from any thread.
pub struct Engine {
    inner: Mutex<Inner>,
    /// Lanes fed by the capture callback.
    lanes: Arc<RwLock<Vec<Arc<Lane>>>>,
    clock: Clock,
    audio_settings: Mutex<AudioSettings>,
    mic_muted: Arc<AtomicBool>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self {
            inner: Mutex::default(),
            lanes: Arc::default(),
            clock: Clock::new(),
            audio_settings: Mutex::new(AudioSettings {
                system: Some(1.0),
                microphone: None,
                separate_tracks: true,
            }),
            mic_muted: Arc::default(),
        }
    }

    /// Audio sources for consumers started from now on. Running consumers keep the audio
    /// layout they started with (a file's track list cannot change mid-file).
    pub fn set_audio_settings(&self, s: AudioSettings) {
        *lock(&self.audio_settings) = s;
    }

    pub fn set_mic_muted(&self, muted: bool) {
        self.mic_muted.store(muted, Ordering::SeqCst);
    }

    pub fn mic_muted(&self) -> bool {
        self.mic_muted.load(Ordering::SeqCst)
    }

    pub fn audio_status(&self) -> Vec<AudioSourceStatus> {
        lock(&self.inner)
            .audio
            .as_ref()
            .map(AudioPipeline::status)
            .unwrap_or_default()
    }

    // ---------------------------------------------------------------- shared resources

    /// The shared GPU device and the size of the captured display.
    fn device(inner: &mut Inner) -> Result<(D3dDevice, (u32, u32))> {
        if let (Some(d), Some(_)) = (&inner.device, &inner.capture) {
            return Ok((d.clone(), inner.display));
        }
        let device = D3dDevice::new()?;
        inner.display = Monitor::primary().capture_size()?;
        inner.device = Some(device.clone());
        Ok((device, inner.display))
    }

    /// Start the capture, or replace the running one without a gap.
    ///
    /// Windows sends the current picture once when a capture starts and then only when the
    /// screen changes. So every new lane needs a capture that starts after it is connected;
    /// otherwise it would record nothing until something moves.
    fn start_capture(&self, inner: &mut Inner, device: &D3dDevice) -> Result<()> {
        let lanes = self.lanes.clone();
        let capture = DisplayCapture::start(
            device,
            Monitor::primary(),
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
        inner.capture = Some(capture);
        Ok(())
    }

    fn lane_for(&self, inner: &mut Inner, config: &LaneConfig) -> Result<(Arc<Lane>, bool)> {
        let existing = [
            inner.replay.as_ref().map(|r| &r.att.lane),
            inner.recording.as_ref().map(|r| &r.att.lane),
        ]
        .into_iter()
        .flatten()
        .find(|l| &l.config == config)
        .cloned();
        if let Some(l) = existing {
            return Ok((l, true));
        }
        let (device, display) = Self::device(inner)?;
        let lane = Lane::start(&device, display, config.clone(), self.clock)?;
        self.lanes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .push(lane.clone());
        if let Err(e) = self.start_capture(inner, &device) {
            self.release_unused_lane(inner, &lane);
            return Err(e);
        }
        Ok((lane, false))
    }

    /// The audio pipeline for new consumers, (re)created if the settings changed and nobody
    /// uses the current one. `None` if no source is enabled.
    fn audio_for(&self, inner: &mut Inner) -> Result<Option<()>> {
        let wanted = lock(&self.audio_settings).clone();
        if let Some(p) = &inner.audio
            && (p.settings == wanted || !p.is_unused())
        {
            if p.settings != wanted {
                tracing::info!(
                    "audio settings changed; they apply once the current recording/replay restarts"
                );
            }
            return Ok(Some(()));
        }
        inner.audio = None;
        if !wanted.any_source() {
            return Ok(None);
        }
        inner.audio = Some(AudioPipeline::start(
            wanted,
            self.clock,
            self.mic_muted.clone(),
        )?);
        Ok(Some(()))
    }

    /// Attach a sink to `lane` and to the audio pipeline. `prefill` runs with both producers
    /// paused (used to start a recording from the replay ring without gaps).
    fn attach(
        &self,
        inner: &mut Inner,
        lane: Arc<Lane>,
        audio: Option<&luhave_settings::AudioEncoding>,
        make_sink: impl FnOnce(&[(StreamKey, Arc<StreamParams>)]) -> Result<SharedSink>,
        prefill: impl FnOnce(&SharedSink),
    ) -> Result<Attachment> {
        let mut streams = vec![(StreamKey::Video, lane.stream.clone())];
        let audio_bitrate = match audio {
            Some(a) if self.audio_for(inner)?.is_some() => {
                if a.codec != AudioCodec::Aac {
                    return Err(EngineError::Invalid(
                        "Opus audio is not supported yet; choose AAC in the profile.".into(),
                    ));
                }
                Some(a.bitrate_kbps)
            }
            _ => None,
        };
        // The file/ring sink needs the audio stream descriptions, which exist only once the
        // audio encoders are created. So attach a forwarding slot to the audio output first
        // (this creates the encoders and returns their streams), then create the real sink
        // and plug it into the slot.
        let pipeline = inner.audio.as_ref().filter(|_| audio_bitrate.is_some());
        let sink_cell: Arc<Mutex<Option<SharedSink>>> = Arc::default();
        let audio_streams = match (pipeline, audio_bitrate) {
            (Some(p), Some(b)) => {
                let forward = shared(Forward(sink_cell.clone()));
                let (id, s) = p.attach(b, forward)?;
                Some((id, s))
            }
            _ => None,
        };
        if let Some((_, s)) = &audio_streams {
            streams.extend(s.iter().cloned());
        }
        let sink = match make_sink(&streams) {
            Ok(s) => s,
            Err(e) => {
                if let (Some(p), Some((id, _))) = (pipeline, &audio_streams) {
                    p.detach(*id);
                }
                return Err(e);
            }
        };
        // Wire the sink in with both producers paused, then prefill.
        let lane_sink = {
            let attach_all = || {
                lane.with_sinks(|sinks| {
                    prefill(&sink);
                    *lock(&sink_cell) = Some(sink.clone());
                    sinks.add(sink.clone())
                })
            };
            match pipeline {
                Some(p) => p.with_outputs_locked(attach_all),
                None => attach_all(),
            }
        };
        Ok(Attachment {
            lane,
            lane_sink,
            audio_sink: audio_streams.map(|(id, _)| id),
            sink,
            streams,
        })
    }

    /// Detach from producers, finish the sink, release lane/capture/audio if unused.
    fn detach(&self, inner: &mut Inner, att: Attachment) -> Result<crate::sinks::SinkEnd> {
        att.lane.detach(att.lane_sink);
        if let (Some(p), Some(id)) = (&inner.audio, att.audio_sink) {
            p.detach(id);
        }
        let end = lock_sink(&att.sink).finish();
        // Release the lane if nobody else uses it.
        let lane_in_use = inner
            .replay
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(&r.att.lane, &att.lane))
            || inner
                .recording
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&r.att.lane, &att.lane));
        let mut release = Ok(());
        if !lane_in_use {
            self.lanes
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|l| !Arc::ptr_eq(l, &att.lane));
            release = att.lane.stop();
            if self
                .lanes
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
            {
                inner.capture = None; // stops WGC
                inner.device = None;
            }
        }
        if inner.audio.as_ref().is_some_and(AudioPipeline::is_unused) {
            inner.audio = None;
        }
        let end = end?;
        release?;
        Ok(end)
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
        let (lane, _) = self.lane_for(&mut inner, &config)?;
        let ring: SharedRing = Arc::new(Mutex::new(ReplayRing::new(
            1_000_000,
            f64::from(spec.duration_secs),
            spec.max_memory_bytes,
        )));
        let ring_for_sink = ring.clone();
        let att = match self.attach(
            &mut inner,
            lane.clone(),
            Some(&spec.profile.audio),
            |_| Ok(shared(RingSink(ring_for_sink))),
            |_| {},
        ) {
            Ok(a) => a,
            Err(e) => {
                self.release_unused_lane(&mut inner, &lane);
                return Err(e);
            }
        };
        tracing::info!(
            secs = spec.duration_secs,
            encoder = lane.encoder_name,
            audio_tracks = att.streams.len() - 1,
            "instant replay started"
        );
        inner.replay = Some(ReplayState {
            att,
            ring,
            target_secs: spec.duration_secs,
            max_bytes: spec.max_memory_bytes,
        });
        Ok(())
    }

    fn release_unused_lane(&self, inner: &mut Inner, lane: &Arc<Lane>) {
        let used = inner
            .replay
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(&r.att.lane, lane))
            || inner
                .recording
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&r.att.lane, lane));
        if !used {
            self.lanes
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|l| !Arc::ptr_eq(l, lane));
            let _ = lane.stop();
            if self
                .lanes
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
            {
                inner.capture = None;
                inner.device = None;
            }
        }
    }

    pub fn stop_replay(&self) -> Result<()> {
        let mut inner = lock(&self.inner);
        let Some(r) = inner.replay.take() else {
            return Ok(());
        };
        let result = self.detach(&mut inner, r.att).map(|_| ());
        tracing::info!("instant replay stopped");
        result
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
                    encoder: Some(r.att.lane.encoder_name),
                    width: r.att.lane.out_size.0,
                    height: r.att.lane.out_size.1,
                    fps: r.att.lane.fps,
                    audio_tracks: (r.att.streams.len() - 1) as u32,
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
                audio_tracks: 0,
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
        let (snapshot, streams, lane) = {
            let inner = lock(&self.inner);
            let r = inner
                .replay
                .as_ref()
                .ok_or_else(|| EngineError::Invalid("instant replay is not running".into()))?;
            let snapshot = lock(&r.ring).snapshot(secs);
            (snapshot, r.att.streams.clone(), r.att.lane.clone())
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
                let params: Vec<&StreamParams> = streams.iter().map(|(_, p)| p.as_ref()).collect();
                let mut mux = Mp4Muxer::create(&output, &params, MuxLayout::Faststart)?;
                let (mut first_us, mut last_us, mut frames) = (None, 0i64, 0u64);
                for p in &snapshot {
                    let Some(i) = streams.iter().position(|(k, _)| *k == p.key) else { continue };
                    if mux.write(i, &p.pkt, p.origin_us)? && p.key == StreamKey::Video {
                        frames += 1;
                        first_us.get_or_insert(p.t_us);
                        last_us = last_us.max(p.t_us);
                    }
                }
                let stats = mux.finish()?;
                let frame_us = 1_000_000 / i64::from(fps.max(1));
                let saved = ReplaySaved {
                    output,
                    duration_secs: (last_us - first_us.unwrap_or(last_us) + frame_us) as f64 / 1e6,
                    frames,
                    bytes: stats.bytes,
                    width,
                    height,
                    fps,
                    encoder,
                    audio_tracks: (streams.len() - 1) as u32,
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
        let (lane, shared_lane) = self.lane_for(&mut inner, &config)?;
        // Sharing with the replay: start from the most recent buffered keyframe (video and
        // audio), so the recording begins immediately and decodes from its first frame.
        let ring = inner
            .replay
            .as_ref()
            .filter(|r| Arc::ptr_eq(&r.att.lane, &lane))
            .map(|r| r.ring.clone());
        let output = spec.output.clone();
        let att = self.attach(
            &mut inner,
            lane.clone(),
            Some(&spec.profile.audio),
            |streams| Ok(shared(FileSink::create(output, streams)?)),
            |sink| {
                if let Some(ring) = &ring {
                    let prefill = lock(ring).since_last_keyframe();
                    let mut s = lock_sink(sink);
                    for p in &prefill {
                        s.packet(p);
                    }
                }
            },
        );
        let att = match att {
            Ok(a) => a,
            Err(e) => {
                self.release_unused_lane(&mut inner, &lane);
                return Err(e);
            }
        };
        tracing::info!(output = %spec.output.display(), encoder = lane.encoder_name, shared = shared_lane, audio_tracks = att.streams.len() - 1, "recording started");
        inner.recording = Some(RecordingState {
            stats_at_start: lane.stats.snapshot(),
            att,
            output: spec.output,
            started: Instant::now(),
            shared: shared_lane,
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
        let lane = rec.att.lane.clone();
        let audio_tracks = (rec.att.streams.len() - 1) as u32;
        let stats = lane.stats.snapshot().since(rec.stats_at_start);
        let end = self.detach(&mut inner, rec.att)?;
        let summary = RecordingSummary {
            output: rec.output,
            encoder: lane.encoder_name,
            width: lane.out_size.0,
            height: lane.out_size.1,
            fps: lane.fps,
            duration_secs: duration.as_secs_f64(),
            shared_encoder: rec.shared,
            audio_tracks,
            captured_frames: stats.captured,
            encoded_frames: end.video_frames,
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

/// Audio-side placeholder that forwards to the real sink once it exists (the real sink
/// needs the audio stream list, which exists only after the audio encoders were created).
struct Forward(Arc<Mutex<Option<SharedSink>>>);

impl crate::sinks::Sink for Forward {
    fn packet(&mut self, p: &Arc<crate::packet::TimedPacket>) {
        if let Some(s) = lock(&self.0).as_ref() {
            lock_sink(s).packet(p);
        }
    }
    fn finish(&mut self) -> Result<crate::sinks::SinkEnd> {
        Ok(crate::sinks::SinkEnd::default())
    }
}
