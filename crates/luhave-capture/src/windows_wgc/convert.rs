//! GPU scale + colour conversion (BGRA → NV12, BT.709 limited range) with the D3D11 video
//! processor, writing straight into the encoder's input surface (a slice of FFmpeg's D3D11
//! texture array). No CPU involvement, no intermediate copies.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::os::raw::c_void;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT_NV12, DXGI_RATIONAL,
};
use windows::core::Interface;

use super::D3dDevice;
use crate::{CaptureError, Result};

pub struct Converter {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    input_size: (u32, u32),
    output_size: (u32, u32),
    /// Input views per WGC surface (the views hold references, so keys stay unique).
    input_views: HashMap<usize, ID3D11VideoProcessorInputView>,
    /// Output views per (encoder texture, array slice).
    output_views: HashMap<(usize, u32), ID3D11VideoProcessorOutputView>,
}

// SAFETY: D3D11 objects are free-threaded and the device has multithread protection on.
// A Converter is used by one thread at a time (callers hold it behind a Mutex).
unsafe impl Send for Converter {}

/// Destination rectangle that fits `input` into `output` preserving aspect ratio (letterbox).
pub(crate) fn fit_rect(input: (u32, u32), output: (u32, u32)) -> RECT {
    let (iw, ih) = (f64::from(input.0.max(1)), f64::from(input.1.max(1)));
    let (ow, oh) = (f64::from(output.0), f64::from(output.1));
    let scale = (ow / iw).min(oh / ih);
    // Even sizes/offsets for 4:2:0 chroma alignment.
    let w = ((iw * scale).round() as i32) & !1;
    let h = ((ih * scale).round() as i32) & !1;
    let x = (((ow as i32) - w) / 2) & !1;
    let y = (((oh as i32) - h) / 2) & !1;
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// Where a picture of size `input` goes within `output`, as (x, y, width, height), all even. Same as
/// what [`Converter`] does, for converting on the processor.
pub fn placement(input: (u32, u32), output: (u32, u32)) -> (u32, u32, u32, u32) {
    let r = fit_rect(input, output);
    (
        r.left as u32,
        r.top as u32,
        (r.right - r.left) as u32,
        (r.bottom - r.top) as u32,
    )
}

impl Converter {
    pub fn new(
        device: &D3dDevice,
        input_size: (u32, u32),
        output_size: (u32, u32),
        fps: u32,
    ) -> Result<Self> {
        let video_device: ID3D11VideoDevice = device
            .device
            .cast()
            .map_err(CaptureError::win("the GPU has no D3D11 video device"))?;
        let video_context: ID3D11VideoContext = device
            .context
            .cast()
            .map_err(CaptureError::win("the GPU has no D3D11 video context"))?;
        let rate = DXGI_RATIONAL {
            Numerator: fps.max(1),
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input_size.0,
            InputHeight: input_size.1,
            OutputFrameRate: rate,
            OutputWidth: output_size.0,
            OutputHeight: output_size.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // SAFETY: desc is a valid, fully initialised struct.
        let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&desc) }.map_err(
            CaptureError::win("creating the GPU video processor enumerator"),
        )?;
        // SAFETY: plain query.
        let nv12 = unsafe { enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_NV12) }
            .map_err(CaptureError::win("checking NV12 output support"))?;
        if nv12 & (D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32) == 0 {
            return Err(CaptureError::Unsupported(
                "the GPU video processor cannot output NV12".into(),
            ));
        }
        // SAFETY: enumerator is valid.
        let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }
            .map_err(CaptureError::win("creating the GPU video processor"))?;

        // SAFETY: all calls configure the processor we just created.
        unsafe {
            video_context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let src = RECT {
                left: 0,
                top: 0,
                right: input_size.0 as i32,
                bottom: input_size.1 as i32,
            };
            video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src));
            let dst = fit_rect(input_size, output_size);
            video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst));
            let out = RECT {
                left: 0,
                top: 0,
                right: output_size.0 as i32,
                bottom: output_size.1 as i32,
            };
            video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&out));
            // Black (limited range) bars when letterboxing.
            let black = D3D11_VIDEO_COLOR {
                Anonymous: D3D11_VIDEO_COLOR_0 {
                    YCbCr: D3D11_VIDEO_COLOR_YCbCrA {
                        Y: 16.0 / 255.0,
                        Cb: 0.5,
                        Cr: 0.5,
                        A: 1.0,
                    },
                },
            };
            video_context.VideoProcessorSetOutputBackgroundColor(&processor, true, &black);
        }
        match video_context.cast::<ID3D11VideoContext1>() {
            // SAFETY: valid processor.
            Ok(ctx1) => unsafe {
                ctx1.VideoProcessorSetStreamColorSpace1(
                    &processor,
                    0,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
                ctx1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                );
            },
            Err(_) => {
                // Pre-Windows 10 path: legacy colour-space flags (BT.709, limited range output).
                let input = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0b0010 }; // YCbCr_Matrix=1 (709), RGB full
                let output = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0b0110 }; // 709 + Nominal_Range=0 (16-235)
                // SAFETY: valid processor.
                unsafe {
                    video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &input);
                    video_context.VideoProcessorSetOutputColorSpace(&processor, &output);
                }
            }
        }

        Ok(Self {
            video_device,
            video_context,
            enumerator,
            processor,
            input_size,
            output_size,
            input_views: HashMap::new(),
            output_views: HashMap::new(),
        })
    }

    pub fn input_size(&self) -> (u32, u32) {
        self.input_size
    }

    pub fn output_size(&self) -> (u32, u32) {
        self.output_size
    }

    /// Queue a conversion of `input` into slice `slice` of the texture array `output`
    /// (an `ID3D11Texture2D*` owned by FFmpeg's frame pool).
    ///
    /// # Safety
    /// `output` must be a valid `ID3D11Texture2D*` created on the same device with
    /// `D3D11_BIND_RENDER_TARGET`, alive for the duration of the call, and `slice` must be
    /// within its array size.
    pub unsafe fn convert(
        &mut self,
        input: &ID3D11Texture2D,
        output: *mut c_void,
        slice: u32,
    ) -> Result<()> {
        // SAFETY: caller guarantees `output` is a live ID3D11Texture2D.
        let out_tex = unsafe { ID3D11Texture2D::from_raw_borrowed(&output) }
            .ok_or_else(|| CaptureError::Unsupported("null encoder surface".into()))?;

        if self.input_views.len() > 8 {
            self.input_views.clear(); // pool was recreated; drop stale views
        }
        let in_key = input.as_raw() as usize;
        if !self.input_views.contains_key(&in_key) {
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let mut view = None;
            // SAFETY: valid resource/enumerator; out-pointer is a local.
            unsafe {
                self.video_device.CreateVideoProcessorInputView(
                    input,
                    &self.enumerator,
                    &desc,
                    Some(&mut view),
                )
            }
            .map_err(CaptureError::win("creating a GPU input view"))?;
            if let Some(v) = view {
                self.input_views.insert(in_key, v);
            }
        }
        let out_key = (output as usize, slice);
        if !self.output_views.contains_key(&out_key) {
            let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                        MipSlice: 0,
                        FirstArraySlice: slice,
                        ArraySize: 1,
                    },
                },
            };
            let mut view = None;
            // SAFETY: valid resource/enumerator; out-pointer is a local.
            unsafe {
                self.video_device.CreateVideoProcessorOutputView(
                    out_tex,
                    &self.enumerator,
                    &desc,
                    Some(&mut view),
                )
            }
            .map_err(CaptureError::win("creating a GPU output view"))?;
            if let Some(v) = view {
                self.output_views.insert(out_key, v);
            }
        }
        let (Some(in_view), Some(out_view)) = (
            self.input_views.get(&in_key),
            self.output_views.get(&out_key),
        ) else {
            return Err(CaptureError::Unsupported(
                "GPU view creation returned nothing".into(),
            ));
        };

        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(in_view.clone())),
            ..Default::default()
        };
        // SAFETY: processor, views and stream are valid; the stream array lives for the call.
        let r = unsafe {
            self.video_context.VideoProcessorBlt(
                &self.processor,
                out_view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        // Release the reference we put into the stream struct.
        // SAFETY: taken exactly once.
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        r.map_err(CaptureError::win("GPU colour conversion"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_rect_letterboxes() {
        // Same aspect: fills.
        let r = fit_rect((2560, 1440), (1920, 1080));
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 1920, 1080));
        // Ultrawide into 16:9: bars top/bottom.
        let r = fit_rect((3440, 1440), (1920, 1080));
        assert_eq!(r.right - r.left, 1920);
        assert!(r.top > 0 && r.bottom < 1080);
        assert_eq!(r.top % 2, 0);
    }
}
