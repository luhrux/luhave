//! Scaling a picture to the output size and converting its colours (Linux), on the processor.

pub(crate) use luhave_capture::linux::{Device, Picture};

use luhave_capture::placement;
use luhave_media::cpu_convert::{CpuConverter, Layout, Placement};
use luhave_media::hw::{FramePool, HwFrame};

use crate::Result;

pub(crate) fn picture_size(p: &Picture<'_>) -> (u32, u32) {
    p.size
}

/// Frames an encoder is fed with.
pub(crate) fn frame_pool(
    _device: &Device,
    (width, height): (u32, u32),
    max_in_flight: u32,
) -> Result<FramePool> {
    Ok(FramePool::in_memory(width, height, max_in_flight)?)
}

pub(crate) struct Convert {
    converter: CpuConverter,
    input: (u32, u32),
    output: (u32, u32),
    layout: Layout,
}

impl Convert {
    pub fn new(_device: &Device, input: (u32, u32), output: (u32, u32), _fps: u32) -> Result<Self> {
        let layout = Layout::Bgrx;
        Ok(Self {
            converter: converter(input, output, layout)?,
            input,
            output,
            layout,
        })
    }

    pub fn input_size(&self) -> (u32, u32) {
        self.input
    }

    pub fn convert(&mut self, _device: &Device, p: &Picture<'_>, out: &HwFrame) -> Result<()> {
        use luhave_capture::linux::PixelOrder;
        let layout = match p.order {
            PixelOrder::Bgrx => Layout::Bgrx,
            PixelOrder::Rgbx => Layout::Rgbx,
        };
        if layout != self.layout {
            self.converter = converter(self.input, self.output, layout)?;
            self.layout = layout;
        }
        Ok(self.converter.convert(p.data, p.stride, out)?)
    }
}

fn converter(input: (u32, u32), output: (u32, u32), layout: Layout) -> Result<CpuConverter> {
    let (x, y, width, height) = placement(input, output);
    let place = Placement {
        x,
        y,
        width,
        height,
    };
    Ok(CpuConverter::new(input, layout, output, place)?)
}
