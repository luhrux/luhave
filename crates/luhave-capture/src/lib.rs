//! Screen capture for Luhave.
//!
//! Windows: Windows Graphics Capture (WGC) delivers frames as GPU textures; a D3D11 video
//! processor scales and converts them to NV12 directly into the encoder's input surfaces,
//! so frames never leave the GPU. Without a usable graphics card, pictures are read back instead and
//! converted on the processor.
//!
//! Linux (PipeWire portal / X11) is planned and not implemented yet.

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("{context}: {source}")]
    Os {
        context: &'static str,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("screen capture is not supported on this system: {0}")]
    Unsupported(String),
}

impl CaptureError {
    #[cfg(windows)]
    pub(crate) fn win(context: &'static str) -> impl FnOnce(windows::core::Error) -> Self {
        move |e| Self::Os {
            context,
            source: Box::new(e),
        }
    }
}

pub type Result<T> = std::result::Result<T, CaptureError>;

#[cfg(windows)]
pub mod windows_wgc;

#[cfg(windows)]
pub use windows_wgc::{CaptureOptions, Converter, D3dDevice, DisplayCapture, Monitor, Target};
