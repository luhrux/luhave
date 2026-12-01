//! Packet consumers attached to an encoder lane.

use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use luhave_media::hw::{EncodedPacket, StreamParams};
use luhave_media::mux::{Mp4Muxer, MuxLayout};

use crate::ring::{ReplayRing, RingPacket};
use crate::{EngineError, Result};

impl RingPacket for EncodedPacket {
    fn ts(&self) -> i64 {
        self.pts()
    }
    fn is_keyframe(&self) -> bool {
        EncodedPacket::is_keyframe(self)
    }
    fn byte_size(&self) -> usize {
        self.size()
    }
}

/// Something that receives every encoded packet of a lane, on the lane's pacer thread.
/// Must not block for long.
pub(crate) trait Sink: Send {
    fn packet(&mut self, p: &Arc<EncodedPacket>) -> Result<()>;
    /// Called once when the sink is detached or the lane stops.
    fn finish(self: Box<Self>) -> Result<SinkEnd>;
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct SinkEnd {
    pub packets: u64,
    pub bytes: u64,
}

pub(crate) type SharedRing = Arc<Mutex<ReplayRing<EncodedPacket>>>;

/// Feeds the instant-replay ring.
pub(crate) struct RingSink(pub SharedRing);

impl Sink for RingSink {
    fn packet(&mut self, p: &Arc<EncodedPacket>) -> Result<()> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(p.clone());
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<SinkEnd> {
        Ok(SinkEnd::default())
    }
}

/// Packets buffered between the encoder and the disk writer (~4 s at 60 fps).
const FILE_QUEUE: usize = 256;

/// Writes a fragmented MP4 on its own thread. Packets before the first keyframe are
/// skipped so the file is decodable from its first frame.
pub(crate) struct FileSink {
    tx: Option<SyncSender<Arc<EncodedPacket>>>,
    handle: Option<JoinHandle<Result<u64>>>,
    started: bool,
    packets: u64,
}

impl FileSink {
    pub fn create(path: PathBuf, stream: &StreamParams) -> Result<Self> {
        let mut muxer = Mp4Muxer::create(&path, stream, MuxLayout::Fragmented)?;
        let (tx, rx) = sync_channel::<Arc<EncodedPacket>>(FILE_QUEUE);
        let handle = std::thread::Builder::new()
            .name("luhave-muxer".into())
            .spawn(move || -> Result<u64> {
                for p in rx {
                    muxer.write(&p)?;
                }
                Ok(muxer.finish()?.bytes)
            })
            .map_err(|e| EngineError::Internal(format!("spawning muxer: {e}")))?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
            started: false,
            packets: 0,
        })
    }
}

impl Sink for FileSink {
    fn packet(&mut self, p: &Arc<EncodedPacket>) -> Result<()> {
        if !self.started {
            if !p.is_keyframe() {
                return Ok(());
            }
            self.started = true;
        }
        let tx = self
            .tx
            .as_ref()
            .ok_or_else(|| EngineError::Internal("file sink closed".into()))?;
        // Blocks only if the disk is ~4 s behind; that backpressure is intended.
        tx.send(p.clone())
            .map_err(|_| EngineError::Internal("the file writer stopped unexpectedly".into()))?;
        self.packets += 1;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<SinkEnd> {
        drop(self.tx.take());
        let bytes = match self.handle.take() {
            Some(h) => h
                .join()
                .map_err(|_| EngineError::Internal("muxer thread panicked".into()))??,
            None => 0,
        };
        Ok(SinkEnd {
            packets: self.packets,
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
