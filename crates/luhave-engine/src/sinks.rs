//! Packet consumers. A sink is shared (`SharedSink`) because both the video lane and the
//! audio pipeline deliver into the same recording file or replay ring.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use luhave_media::mux::{Mp4Muxer, MuxLayout};
use luhave_media::packet::StreamParams;

use crate::packet::{StreamKey, TimedPacket};
use crate::pause::{Cutter, Verdict};
use crate::ring::{ReplayRing, RingPacket};
use crate::{EngineError, Result};

/// Receives packets on the producer's thread (video pacer or audio mixer); must not block
/// for long. Errors are kept by the sink and reported by `finish`.
pub(crate) trait Sink: Send {
    fn packet(&mut self, p: &Arc<TimedPacket>);
    /// Leave out what happens while paused. Needs a keyframe afterwards.
    fn set_paused(&mut self, _paused: bool, _now_us: i64) {}
    fn finish(&mut self) -> Result<SinkEnd>;
}

pub(crate) type SharedSink = Arc<Mutex<Box<dyn Sink>>>;

pub(crate) fn shared(s: impl Sink + 'static) -> SharedSink {
    Arc::new(Mutex::new(Box::new(s)))
}

pub(crate) fn lock_sink(s: &SharedSink) -> std::sync::MutexGuard<'_, Box<dyn Sink>> {
    s.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct SinkEnd {
    pub video_frames: u64,
    pub bytes: u64,
}

pub(crate) type SharedRing = Arc<Mutex<ReplayRing<TimedPacket>>>;

/// Feeds the instant-replay ring.
pub(crate) struct RingSink(pub SharedRing);

impl Sink for RingSink {
    fn packet(&mut self, p: &Arc<TimedPacket>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(p.clone());
    }
    fn finish(&mut self) -> Result<SinkEnd> {
        Ok(SinkEnd::default())
    }
}

/// Packets buffered between producers and the disk writer (~3 s of video + audio).
const FILE_QUEUE: usize = 512;

/// Sound packets kept until the cutter knows what to do with them (a few seconds).
const MAX_UNDECIDED: usize = 1024;

/// Writes a fragmented MP4 on its own thread. Nothing is written before the first video
/// keyframe, so the file is decodable from its first frame.
pub(crate) struct FileSink {
    /// With the time to cut before the packet.
    tx: Option<SyncSender<(Arc<TimedPacket>, i64)>>,
    handle: Option<JoinHandle<Result<(u64, u64)>>>,
    cutter: Cutter,
    /// Sound the cutter could not decide about yet.
    undecided: VecDeque<Arc<TimedPacket>>,
    error: Option<EngineError>,
}

impl FileSink {
    pub fn create(path: PathBuf, streams: &[(StreamKey, Arc<StreamParams>)]) -> Result<Self> {
        let params: Vec<&StreamParams> = streams.iter().map(|(_, p)| p.as_ref()).collect();
        let mut muxer = Mp4Muxer::create(&path, &params, MuxLayout::Fragmented)?;
        let index: HashMap<StreamKey, usize> = streams
            .iter()
            .enumerate()
            .map(|(i, (k, _))| (*k, i))
            .collect();
        let find = |video: bool| {
            streams
                .iter()
                .find(|(k, _)| (*k == StreamKey::Video) == video)
                .map(|(_, p)| p)
        };
        let (video, audio) = (find(true), find(false));
        let (tx, rx) = sync_channel::<(Arc<TimedPacket>, i64)>(FILE_QUEUE);
        let handle = std::thread::Builder::new()
            .name("luhave-muxer".into())
            .spawn(move || -> Result<(u64, u64)> {
                let mut video_frames = 0u64;
                for (p, cut) in rx {
                    let Some(&i) = index.get(&p.key) else {
                        continue;
                    };
                    if muxer.write(i, &p.pkt, p.origin_us, cut)? && p.key == StreamKey::Video {
                        video_frames += 1;
                    }
                }
                Ok((muxer.finish()?.bytes, video_frames))
            })
            .map_err(|e| EngineError::Internal(format!("spawning muxer: {e}")))?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
            cutter: Cutter::new(
                video.map_or(60, |v| v.units_per_sec()),
                audio.map_or(48_000, |a| a.units_per_sec()),
            ),
            undecided: VecDeque::new(),
            error: None,
        })
    }
}

impl FileSink {
    fn audio(&mut self, p: Arc<TimedPacket>) {
        let StreamKey::Audio(track) = p.key else {
            return;
        };
        match self.cutter.audio(track, p.pkt.pts(), p.t_us) {
            Verdict::Write(cut) => self.write(&p, cut),
            Verdict::Drop => {}
            Verdict::Later => {
                if self.undecided.len() == MAX_UNDECIDED {
                    self.undecided.pop_front(); // long past; the pause goes on
                }
                self.undecided.push_back(p);
            }
        }
    }

    fn write(&mut self, p: &Arc<TimedPacket>, cut: i64) {
        if self.error.is_some() {
            return;
        }
        let Some(tx) = self.tx.as_ref() else { return };
        // Blocks only if the disk is seconds behind; that backpressure is intended.
        if tx.send((p.clone(), cut)).is_err() {
            self.error = Some(EngineError::Internal(
                "the file writer stopped unexpectedly".into(),
            ));
            tracing::error!("file writer stopped; recording data is being lost");
        }
    }
}

impl Sink for FileSink {
    fn packet(&mut self, p: &Arc<TimedPacket>) {
        match p.key {
            StreamKey::Video => {
                let v = self.cutter.video(p.pkt.pts(), p.t_us, p.is_keyframe());
                let Verdict::Write(cut) = v else { return };
                self.write(p, cut);
                for p in std::mem::take(&mut self.undecided) {
                    self.audio(p);
                }
            }
            StreamKey::Audio(_) => self.audio(p.clone()),
        }
    }

    fn set_paused(&mut self, paused: bool, now_us: i64) {
        self.cutter.set_paused(paused, now_us);
    }

    fn finish(&mut self) -> Result<SinkEnd> {
        drop(self.tx.take());
        let joined = match self.handle.take() {
            Some(h) => Some(
                h.join()
                    .map_err(|_| EngineError::Internal("muxer thread panicked".into()))?,
            ),
            None => None,
        };
        if let Some(e) = self.error.take() {
            return Err(e);
        }
        let (bytes, video_frames) = joined.transpose()?.unwrap_or((0, 0));
        Ok(SinkEnd {
            video_frames,
            bytes,
        })
    }
}

impl Drop for FileSink {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
