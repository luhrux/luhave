//! One picture of a display or window, read back to system memory.

use std::sync::mpsc::sync_channel;
use std::time::Duration;

use super::{CaptureOptions, D3dDevice, DisplayCapture, Readback, Target};
use crate::{CaptureError, Result};

/// Windows sends the current picture right after a capture starts, even on a still screen.
const TIMEOUT: Duration = Duration::from_secs(3);

/// Tightly packed pixels: 4 bytes each (blue, green, red, unused), top row first.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub bgrx: Vec<u8>,
}

/// Take one picture of `target`, without the mouse pointer. Independent of running captures.
pub fn capture_still(target: Target) -> Result<Image> {
    let device = D3dDevice::new()?;
    let (tx, rx) = sync_channel(1);
    let dev = device.clone();
    let capture = DisplayCapture::start(
        &device,
        target,
        CaptureOptions {
            capture_cursor: false,
            min_update_interval_100ns: None,
        },
        move |tex, _| {
            // Only the first picture is used; later ones find the channel full or closed.
            let _ = tx.try_send(Readback::start(&dev, tex));
        },
    )?;
    let copy = rx.recv_timeout(TIMEOUT).map_err(|_| {
        CaptureError::Unsupported("Windows did not deliver a picture of the screen".into())
    })??;
    drop(capture);
    let (width, height) = copy.size();
    let row = width as usize * 4;
    let mut bgrx = Vec::with_capacity(row * height as usize);
    copy.read(&device, |data, stride| {
        for line in data.chunks(stride) {
            bgrx.extend_from_slice(&line[..row]);
        }
    })?;
    Ok(Image {
        width,
        height,
        bgrx,
    })
}
