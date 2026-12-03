//! Windows capture: D3D11 device, Windows Graphics Capture session, GPU converter.

mod convert;
mod device;
mod readback;
mod still;
mod target;
mod wgc;

pub use convert::{Converter, placement};
pub use device::D3dDevice;
pub use readback::Readback;
pub use still::{Image, capture_still};
pub use target::{DisplayInfo, Monitor, Target, Window, displays};
pub use wgc::{CaptureOptions, DisplayCapture};

/// The GPU texture type frames are delivered as (re-exported so engine code does not
/// need its own `windows` dependency).
pub type Texture = windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

/// Width and height of a texture.
pub fn texture_size(t: &Texture) -> (u32, u32) {
    let mut desc = Default::default();
    // SAFETY: GetDesc only writes into the provided struct.
    unsafe { t.GetDesc(&mut desc) };
    (desc.Width, desc.Height)
}
