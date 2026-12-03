//! Audio pipeline: capture sources → mixer (fixed latency behind real time) → tracks →
//! AAC encoders (one set per requested bitrate) → sinks.
//!
//! Tracks: 0 = mix of all enabled sources (what players play by default); when separate
//! tracks are enabled and more than one source is active, one extra track per source.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use luhave_audio::timeline::{SampleTimeline, sample_index, sample_micros};
use luhave_audio::{AudioSource, Input, SourceKind, SourceStatus};
use luhave_core::clock::Clock;
use luhave_media::audio::AacEncoder;
use luhave_media::packet::EncodedPacket;
use serde::Serialize;

use crate::lane::{Sinks, lock};
use crate::packet::{StreamKey, StreamList, TimedPacket};
use crate::sinks::SharedSink;
use crate::{EngineError, Result};

/// How far behind real time the mixer runs, so late-arriving device buffers still land
/// in the right place (WASAPI delivers in ~10 ms chunks).
const LATENCY_US: i64 = 150_000;
const FRAME: usize = 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceSettings {
    /// Linear gain; 1.0 = unchanged.
    pub volume: f32,
    /// `None` = the default device.
    pub device: Option<String>,
}

/// Which sources to capture.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSettings {
    /// Everything the computer plays, the game included.
    pub system: Option<DeviceSettings>,
    /// Only the game, with this gain. See [`crate::Engine::set_game`].
    pub game: Option<f32>,
    pub microphone: Option<DeviceSettings>,
    pub separate_tracks: bool,
}

impl AudioSettings {
    pub fn any_source(&self) -> bool {
        self.system.is_some() || self.game.is_some() || self.microphone.is_some()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioSourceStatus {
    pub source: &'static str,
    pub state: &'static str,
    pub error: Option<String>,
}

struct Source {
    kind: SourceKind,
    volume: f32,
    timeline: Arc<Mutex<SampleTimeline>>,
    status: Arc<Mutex<SourceStatus>>,
    _capture: AudioSource,
}

#[derive(Clone, Copy)]
enum Track {
    Mix,
    Single(usize),
}

struct Output {
    bitrate_kbps: u32,
    encoders: Vec<AacEncoder>,
    streams: StreamList,
    sinks: Sinks,
}

pub(crate) struct AudioPipeline {
    pub settings: AudioSettings,
    sources: Arc<Vec<Source>>,
    tracks: Vec<Track>,
    outputs: Arc<Mutex<Vec<Output>>>,
    stop: Arc<AtomicBool>,
    mixer: Option<JoinHandle<()>>,
}

impl AudioPipeline {
    pub fn start(
        settings: AudioSettings,
        clock: Clock,
        mic_muted: Arc<AtomicBool>,
        game: &Arc<AtomicU32>,
    ) -> Result<Self> {
        let mut sources = Vec::new();
        let wanted = [
            settings.system.as_ref().map(|s| {
                let device = s.device.clone();
                (Input::System { device }, s.volume)
            }),
            settings
                .game
                .map(|volume| (Input::Game { pid: game.clone() }, volume)),
            settings.microphone.as_ref().map(|s| {
                let device = s.device.clone();
                (Input::Microphone { device }, s.volume)
            }),
        ];
        for (input, volume) in wanted.into_iter().flatten() {
            let kind = input.kind();
            let timeline = Arc::new(Mutex::new(SampleTimeline::new(2.0)));
            let status = Arc::new(Mutex::new(SourceStatus::Starting));
            let capture = AudioSource::start(input, clock, timeline.clone(), status.clone())
                .map_err(|e| {
                    EngineError::Internal(format!("starting {} audio: {e}", kind.name()))
                })?;
            sources.push(Source {
                kind,
                volume,
                timeline,
                status,
                _capture: capture,
            });
        }
        if sources.is_empty() {
            return Err(EngineError::Invalid("no audio source is enabled".into()));
        }
        let mut tracks = vec![Track::Mix];
        if settings.separate_tracks && sources.len() > 1 {
            tracks.extend((0..sources.len()).map(Track::Single));
        }
        let sources = Arc::new(sources);
        let outputs: Arc<Mutex<Vec<Output>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let mixer = {
            let (sources, outputs, stop, tracks) = (
                sources.clone(),
                outputs.clone(),
                stop.clone(),
                tracks.clone(),
            );
            std::thread::Builder::new()
                .name("luhave-audio-mixer".into())
                .spawn(move || mix_loop(clock, &sources, &tracks, &outputs, &mic_muted, &stop))
                .map_err(|e| EngineError::Internal(format!("spawning audio mixer: {e}")))?
        };
        tracing::info!(
            sources = sources.len(),
            tracks = tracks.len(),
            "audio pipeline started"
        );
        Ok(Self {
            settings,
            sources,
            tracks,
            outputs,
            stop,
            mixer: Some(mixer),
        })
    }

    /// Attach `sink` to the encoder set for `bitrate_kbps` (created if needed). Returns the
    /// sink id and the audio stream descriptions to put in the file.
    pub fn attach(&self, bitrate_kbps: u32, sink: SharedSink) -> Result<(u64, StreamList)> {
        let mut outputs = lock(&self.outputs);
        if !outputs.iter().any(|o| o.bitrate_kbps == bitrate_kbps) {
            let mut encoders = Vec::new();
            let mut streams = Vec::new();
            for i in 0..self.tracks.len() {
                let enc = AacEncoder::new(bitrate_kbps)?;
                streams.push((StreamKey::Audio(i as u8), Arc::new(enc.stream_params()?)));
                encoders.push(enc);
            }
            outputs.push(Output {
                bitrate_kbps,
                encoders,
                streams,
                sinks: Sinks::default(),
            });
        }
        let out = outputs
            .iter_mut()
            .find(|o| o.bitrate_kbps == bitrate_kbps)
            .ok_or_else(|| EngineError::Internal("audio output vanished".into()))?;
        let id = out.sinks.add(sink);
        Ok((id, out.streams.clone()))
    }

    /// Stop delivering to a sink (the caller finishes it).
    pub fn detach(&self, id: u64) {
        let mut outputs = lock(&self.outputs);
        for o in outputs.iter_mut() {
            o.sinks.remove(id);
        }
    }

    /// Hold the outputs lock while `f` runs (no audio is delivered meanwhile).
    pub fn with_outputs_locked<R>(&self, f: impl FnOnce() -> R) -> R {
        let _g = lock(&self.outputs);
        f()
    }

    pub fn status(&self) -> Vec<AudioSourceStatus> {
        self.sources
            .iter()
            .map(|s| {
                let st = lock(&s.status).clone();
                let (state, error) = match st {
                    SourceStatus::Starting => ("starting", None),
                    SourceStatus::Running => ("running", None),
                    SourceStatus::Waiting => ("waiting", None),
                    SourceStatus::Error(e) => ("error", Some(e)),
                    SourceStatus::Stopped => ("stopped", None),
                };
                AudioSourceStatus {
                    source: s.kind.name(),
                    state,
                    error,
                }
            })
            .collect()
    }

    pub fn is_unused(&self) -> bool {
        lock(&self.outputs).iter().all(|o| o.sinks.is_empty())
    }
}

impl Drop for AudioPipeline {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.mixer.take() {
            let _ = h.join();
        }
        tracing::info!("audio pipeline stopped");
    }
}

fn mix_loop(
    clock: Clock,
    sources: &[Source],
    tracks: &[Track],
    outputs: &Mutex<Vec<Output>>,
    mic_muted: &AtomicBool,
    stop: &AtomicBool,
) {
    let mut next = sample_index(clock.now_micros() - LATENCY_US);
    let mut bufs: Vec<(Vec<f32>, Vec<f32>)> = sources
        .iter()
        .map(|_| (vec![0.0; FRAME], vec![0.0; FRAME]))
        .collect();
    let (mut tl, mut tr) = (vec![0.0f32; FRAME], vec![0.0f32; FRAME]);
    let mut packets: Vec<EncodedPacket> = Vec::new();
    let mut warned = false;

    let run_frame = |next: i64,
                     bufs: &mut Vec<(Vec<f32>, Vec<f32>)>,
                     tl: &mut Vec<f32>,
                     tr: &mut Vec<f32>,
                     packets: &mut Vec<EncodedPacket>,
                     warned: &mut bool| {
        let muted = mic_muted.load(Ordering::Relaxed);
        for (src, (l, r)) in sources.iter().zip(bufs.iter_mut()) {
            lock(&src.timeline).take(next, l, r);
            let gain = if muted && src.kind == SourceKind::Microphone {
                0.0
            } else {
                src.volume
            };
            if gain != 1.0 {
                l.iter_mut().chain(r.iter_mut()).for_each(|s| *s *= gain);
            }
        }
        let mut outs = lock(outputs);
        for (ti, track) in tracks.iter().enumerate() {
            match track {
                Track::Mix => {
                    tl.fill(0.0);
                    tr.fill(0.0);
                    for (l, r) in bufs.iter() {
                        for i in 0..FRAME {
                            tl[i] += l[i];
                            tr[i] += r[i];
                        }
                    }
                    tl.iter_mut()
                        .chain(tr.iter_mut())
                        .for_each(|s| *s = s.clamp(-1.0, 1.0));
                }
                Track::Single(si) => {
                    tl.copy_from_slice(&bufs[*si].0);
                    tr.copy_from_slice(&bufs[*si].1);
                }
            }
            for out in outs.iter_mut() {
                if out.sinks.is_empty() {
                    continue;
                }
                let Some(enc) = out.encoders.get_mut(ti) else {
                    continue;
                };
                if let Err(e) = enc.encode(tl, tr, next, packets) {
                    if !*warned {
                        tracing::error!(error = %e, "audio encoding failed");
                        *warned = true;
                    }
                    continue;
                }
                for pkt in packets.drain(..) {
                    let t_us = sample_micros(pkt.pts());
                    out.sinks.deliver(&Arc::new(TimedPacket {
                        key: StreamKey::Audio(ti as u8),
                        pkt,
                        origin_us: 0,
                        t_us,
                    }));
                }
            }
        }
    };

    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(10));
        let target = sample_index(clock.now_micros() - LATENCY_US);
        if target - next > 48_000 * 2 {
            // Fell far behind (e.g. system suspend): skip ahead rather than catch up.
            tracing::warn!(
                skipped_ms = (target - next) / 48,
                "audio mixer skipped ahead"
            );
            next = target - FRAME as i64;
        }
        while next + FRAME as i64 <= target {
            run_frame(next, &mut bufs, &mut tl, &mut tr, &mut packets, &mut warned);
            next += FRAME as i64;
        }
    }
}
