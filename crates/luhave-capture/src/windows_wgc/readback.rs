//! Reading a captured picture back into system memory.

use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Texture2D,
};

use super::{D3dDevice, texture_size};
use crate::{CaptureError, Result};

/// A copy of a picture in a texture the processor can read.
pub struct Readback {
    staging: ID3D11Texture2D,
    size: (u32, u32),
}

// SAFETY: D3D11 objects are free-threaded and the device has multithread protection on.
unsafe impl Send for Readback {}

impl Readback {
    /// Queue a copy of `tex` (4 bytes per pixel).
    pub fn start(device: &D3dDevice, tex: &ID3D11Texture2D) -> Result<Self> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: GetDesc only writes into the provided struct.
        unsafe { tex.GetDesc(&mut desc) };
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.MiscFlags = 0;
        let mut staging = None;
        // SAFETY: valid description and out-pointer.
        unsafe {
            device
                .device
                .CreateTexture2D(&desc, None, Some(&mut staging))
        }
        .map_err(CaptureError::win("creating a texture to read from"))?;
        let staging =
            staging.ok_or_else(|| CaptureError::Unsupported("no texture returned".into()))?;
        let copy = Self {
            size: texture_size(&staging),
            staging,
        };
        copy.queue(device, tex);
        Ok(copy)
    }

    /// Queue a copy of another picture of the same size and format, replacing the previous one.
    pub fn update(&self, device: &D3dDevice, tex: &ID3D11Texture2D) -> Result<()> {
        if texture_size(tex) != self.size {
            return Err(CaptureError::Unsupported("the picture size changed".into()));
        }
        self.queue(device, tex);
        Ok(())
    }

    fn queue(&self, device: &D3dDevice, tex: &ID3D11Texture2D) {
        // SAFETY: both textures are on this device and have the same size and format.
        unsafe { device.context.CopyResource(&self.staging, tex) };
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Wait for the copy and look at its pixels: 4 bytes each (blue, green, red, unused), top row
    /// first. The second argument is the number of bytes per row; the last row may be shorter.
    pub fn read<R>(&self, device: &D3dDevice, f: impl FnOnce(&[u8], usize) -> R) -> Result<R> {
        /// Unmaps also if `f` panics.
        struct Mapped<'a>(&'a D3dDevice, &'a ID3D11Texture2D);
        impl Drop for Mapped<'_> {
            fn drop(&mut self) {
                // SAFETY: the texture is mapped.
                unsafe { self.0.context.Unmap(self.1, 0) };
            }
        }
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: valid staging texture and out-pointer.
        unsafe {
            device
                .context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
        }
        .map_err(CaptureError::win("reading the picture"))?;
        let _mapped = Mapped(device, &self.staging);
        let stride = map.RowPitch as usize;
        let row = self.size.0 as usize * 4;
        if map.pData.is_null() || self.size.1 == 0 || stride < row {
            return Err(CaptureError::Unsupported("the picture is empty".into()));
        }
        let len = stride * (self.size.1 as usize - 1) + row;
        // SAFETY: the mapping holds that many bytes and stays valid until `_mapped` is dropped.
        let data = unsafe { std::slice::from_raw_parts(map.pData.cast::<u8>(), len) };
        Ok(f(data, stride))
    }
}
