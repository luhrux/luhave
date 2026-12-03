//! Linux: the desktop shares a screen or window through PipeWire, after asking the user.
//!
//! This is the only way that works on every Wayland desktop, and it also works on X11 where the
//! desktop has the same service (GNOME and KDE do). Pictures come in ordinary memory.

mod portal;
mod stream;

pub use portal::Shared;
pub use stream::{CaptureOptions, DisplayCapture, Target};

/// What captures need from the system; nothing on Linux so far.
#[derive(Debug, Clone)]
pub struct Device;

impl Device {
    pub fn new() -> crate::Result<Self> {
        Ok(Self)
    }
}

/// How the 4 bytes of a pixel are ordered; the fourth is unused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelOrder {
    Bgrx,
    Rgbx,
}

/// Take one picture of `target`. Independent of running captures. The mouse pointer is in it if the
/// desktop draws it into what it shares.
pub fn capture_still(target: Target) -> crate::Result<crate::Image> {
    target.picture(|p| {
        let row = p.size.0 as usize * 4;
        let mut bgrx = Vec::with_capacity(row * p.size.1 as usize);
        for line in p.data.chunks(p.stride).take(p.size.1 as usize) {
            bgrx.extend_from_slice(&line[..row]);
        }
        if p.order == PixelOrder::Rgbx {
            for px in bgrx.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
        }
        crate::Image {
            width: p.size.0,
            height: p.size.1,
            bgrx,
        }
    })
}

/// A picture, valid during the callback.
pub struct Picture<'a> {
    /// Rows from top to bottom; the last one may be shorter than the others.
    pub data: &'a [u8],
    /// Bytes per row.
    pub stride: usize,
    pub size: (u32, u32),
    pub order: PixelOrder,
}
