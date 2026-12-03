//! Scaling a captured picture to the output size and converting its colours (Windows): on the
//! graphics card if possible, otherwise on the processor.

pub(crate) use luhave_capture::D3dDevice as Device;
pub(crate) use luhave_capture::windows_wgc::{Texture as Picture, texture_size as picture_size};

use luhave_capture::windows_wgc::Readback;
use luhave_capture::{Converter, placement};
use luhave_media::cpu_convert::{CpuConverter, Layout, Placement};
use luhave_media::hw::{FramePool, HwFrame};

use crate::Result;

/// Frames an encoder is fed with, on the device the pictures are on.
pub(crate) fn frame_pool(
    device: &Device,
    (width, height): (u32, u32),
    max_in_flight: u32,
) -> Result<FramePool> {
    Ok(if device.has_video() {
        // SAFETY: owned device reference; the device is multithread-protected.
        unsafe {
            FramePool::new(
                device.new_raw_device_ref(),
                device.vendor_id(),
                width,
                height,
                max_in_flight,
            )
        }
    } else {
        FramePool::in_memory(width, height, max_in_flight)
    }?)
}

pub(crate) enum Convert {
    Gpu(Converter),
    Processor {
        converter: CpuConverter,
        /// Reused for every picture.
        copy: Option<Readback>,
    },
}

impl Convert {
    pub fn new(device: &Device, input: (u32, u32), output: (u32, u32), fps: u32) -> Result<Self> {
        if device.has_video() {
            return Ok(Self::Gpu(Converter::new(device, input, output, fps)?));
        }
        let (x, y, width, height) = placement(input, output);
        let place = Placement {
            x,
            y,
            width,
            height,
        };
        Ok(Self::Processor {
            converter: CpuConverter::new(input, Layout::Bgrx, output, place)?,
            copy: None,
        })
    }

    pub fn input_size(&self) -> (u32, u32) {
        match self {
            Self::Gpu(c) => c.input_size(),
            Self::Processor { converter, .. } => converter.input_size(),
        }
    }

    pub fn convert(&mut self, device: &Device, tex: &Picture, out: &HwFrame) -> Result<()> {
        match self {
            // SAFETY: out is a live render-target surface on the same device (lanes on a device
            // with video functions use GPU frames), and outlives the call.
            Self::Gpu(c) => Ok(unsafe { c.convert(tex, out.texture(), out.slice()) }?),
            Self::Processor { converter, copy } => {
                let copy = match copy {
                    Some(c) => {
                        c.update(device, tex)?;
                        c
                    }
                    None => copy.insert(Readback::start(device, tex)?),
                };
                Ok(copy.read(device, |px, stride| converter.convert(px, stride, out))??)
            }
        }
    }
}
