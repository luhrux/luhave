//! One picture of a display, read back to system memory.

use std::sync::mpsc::sync_channel;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Texture2D,
};

use super::{CaptureOptions, D3dDevice, DisplayCapture, Monitor, texture_size};
use crate::{CaptureError, Result};

/// Windows sends the current picture right after a capture starts, even on a still screen.
const TIMEOUT: Duration = Duration::from_secs(3);

/// Tightly packed pixels: 4 bytes each (blue, green, red, unused), top row first.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub bgrx: Vec<u8>,
}

/// Take one picture of `monitor`, without the mouse pointer. Independent of running captures.
pub fn capture_still(monitor: Monitor) -> Result<Image> {
    let device = D3dDevice::new()?;
    let (tx, rx) = sync_channel(1);
    let dev = device.clone();
    let capture = DisplayCapture::start(
        &device,
        monitor,
        CaptureOptions {
            capture_cursor: false,
            min_update_interval_100ns: None,
        },
        move |tex, _| {
            // Only the first picture is used; later ones find the channel full or closed.
            let _ = tx.try_send(copy_to_staging(&dev, tex));
        },
    )?;
    let staging = rx.recv_timeout(TIMEOUT).map_err(|_| {
        CaptureError::Unsupported("Windows did not deliver a picture of the screen".into())
    })??;
    drop(capture);
    read(&device, &staging)
}

/// Queue a GPU copy into a texture the CPU can read.
fn copy_to_staging(device: &D3dDevice, tex: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: GetDesc only writes into the provided struct.
    unsafe { tex.GetDesc(&mut desc) };
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    desc.MiscFlags = 0;
    let mut staging = None;
    // SAFETY: valid description and out-pointer; both textures have the same size and format.
    unsafe {
        device
            .device
            .CreateTexture2D(&desc, None, Some(&mut staging))
            .map_err(CaptureError::win("creating the screenshot texture"))?;
        let staging = staging
            .ok_or_else(|| CaptureError::Unsupported("no screenshot texture returned".into()))?;
        device.context.CopyResource(&staging, tex);
        Ok(staging)
    }
}

fn read(device: &D3dDevice, staging: &ID3D11Texture2D) -> Result<Image> {
    let (width, height) = texture_size(staging);
    let row = width as usize * 4;
    let mut bgrx = Vec::with_capacity(row * height as usize);
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: Map waits for the copy and returns `height` rows of `RowPitch` (>= row) bytes,
    // valid until Unmap.
    unsafe {
        device
            .context
            .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
            .map_err(CaptureError::win("reading the screenshot"))?;
        for y in 0..height as usize {
            let src = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
            bgrx.extend_from_slice(std::slice::from_raw_parts(src, row));
        }
        device.context.Unmap(staging, 0);
    }
    Ok(Image {
        width,
        height,
        bgrx,
    })
}
