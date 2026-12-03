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

/// Where a picture of size `input` goes within `output` without being distorted, as (x, y, width,
/// height), all even for the halved colour resolution. The rest stays black.
pub fn placement(input: (u32, u32), output: (u32, u32)) -> (u32, u32, u32, u32) {
    let (iw, ih) = (f64::from(input.0.max(1)), f64::from(input.1.max(1)));
    let (ow, oh) = (f64::from(output.0), f64::from(output.1));
    let scale = (ow / iw).min(oh / ih);
    let w = ((iw * scale).round() as u32) & !1;
    let h = ((ih * scale).round() as u32) & !1;
    let x = (output.0.saturating_sub(w) / 2) & !1;
    let y = (output.1.saturating_sub(h) / 2) & !1;
    (x, y, w, h)
}

#[cfg(windows)]
pub mod windows_wgc;

#[cfg(windows)]
pub use windows_wgc::{CaptureOptions, Converter, D3dDevice, DisplayCapture, Monitor, Target};
