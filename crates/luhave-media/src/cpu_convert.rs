//! Scaling and colour conversion on the processor (BGRX or RGBX → NV12, BT.709 limited range), for
//! Linux and for computers whose graphics device has no video processor. The GPU counterpart is `Converter`
//! in the capture crate.

use std::ptr;

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check};
use crate::hw::HwFrame;
use crate::image::Sws;

/// Where the picture goes within the output; the rest is black. All values are even.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// The order of a pixel's 4 bytes; the last one is unused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Bgrx,
    Rgbx,
}

pub struct CpuConverter {
    sws: Sws,
    input: (u32, u32),
    output: (u32, u32),
    place: Placement,
}

// SAFETY: the scaler is owned and used by one thread at a time (methods take `&mut self`).
unsafe impl Send for CpuConverter {}

impl CpuConverter {
    pub fn new(
        input: (u32, u32),
        layout: Layout,
        output: (u32, u32),
        place: Placement,
    ) -> Result<Self> {
        let bad = || MediaError::Unsupported("invalid picture size".into());
        let dim = |v: u32| i32::try_from(v).ok().filter(|v| (1..=32_768).contains(v));
        let size = |(w, h)| Some((dim(w)?, dim(h)?));
        let (iw, ih) = size(input).ok_or_else(bad)?;
        let (pw, ph) = size((place.width, place.height)).ok_or_else(bad)?;
        let even = [place.x, place.y, place.width, place.height]
            .iter()
            .all(|v| v.is_multiple_of(2));
        if !even || place.x + place.width > output.0 || place.y + place.height > output.1 {
            return Err(bad());
        }
        // SAFETY: plain constructor.
        let sws = Sws(unsafe {
            ff::sws_getContext(
                iw,
                ih,
                match layout {
                    Layout::Bgrx => ff::AVPixelFormat::AV_PIX_FMT_BGR0,
                    Layout::Rgbx => ff::AVPixelFormat::AV_PIX_FMT_RGB0,
                },
                pw,
                ph,
                ff::AVPixelFormat::AV_PIX_FMT_NV12,
                ff::SwsFlags::SWS_BILINEAR as i32,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        });
        if sws.0.is_null() {
            return Err(MediaError::Unsupported(
                "cannot convert the screen's colours".into(),
            ));
        }
        // SAFETY: valid scaler; the coefficient tables are static.
        check("choosing the colour conversion", unsafe {
            let bt709 = ff::sws_getCoefficients(ff::SWS_CS_ITU709);
            let (full, limited, one) = (1, 0, 1 << 16);
            ff::sws_setColorspaceDetails(sws.0, bt709, full, bt709, limited, 0, one, one)
        })?;
        Ok(Self {
            sws,
            input,
            output,
            place,
        })
    }

    pub fn input_size(&self) -> (u32, u32) {
        self.input
    }

    /// Convert a picture (`stride` bytes per row)
    /// into a frame from [`crate::hw::FramePool::in_memory`].
    pub fn convert(&mut self, picture: &[u8], stride: usize, out: &HwFrame) -> Result<()> {
        let (w, h) = (self.input.0 as usize, self.input.1 as usize);
        let stride_i32 = i32::try_from(stride)
            .ok()
            .filter(|_| stride >= w * 4 && picture.len() >= stride * (h - 1) + w * 4)
            .ok_or_else(|| MediaError::Unsupported("picture data is too short".into()))?;
        let Some((planes, strides)) = out.memory_planes(self.output) else {
            return Err(MediaError::Unsupported("not a frame in memory".into()));
        };
        let p = self.place;
        let (x, y) = (p.x as usize, p.y as usize);
        // SAFETY: `memory_planes` returns writable NV12 planes of the output size; the placement
        // was checked to lie inside them, and the input length above.
        unsafe {
            if (p.width, p.height) != self.output {
                let rows = self.output.1 as usize;
                ptr::write_bytes(planes[0], 16, strides[0] as usize * rows);
                ptr::write_bytes(planes[1], 128, strides[1] as usize * (rows / 2));
            }
            let dst = [
                planes[0].add(y * strides[0] as usize + x),
                // Half the rows; x stays, because the two colour values are interleaved.
                planes[1].add(y / 2 * strides[1] as usize + x),
                ptr::null_mut(),
                ptr::null_mut(),
            ];
            let dst_stride = [strides[0], strides[1], 0, 0];
            let src = [picture.as_ptr(), ptr::null(), ptr::null(), ptr::null()];
            let src_stride = [stride_i32, 0, 0, 0];
            let rows = ff::sws_scale(
                self.sws.0,
                src.as_ptr(),
                src_stride.as_ptr(),
                0,
                h as i32,
                dst.as_ptr(),
                dst_stride.as_ptr(),
            );
            check("converting the screen's colours", rows)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::FramePool;

    /// (Y, Cb, Cr) at a pixel.
    fn at(f: &HwFrame, size: (u32, u32), x: usize, y: usize) -> (u8, u8, u8) {
        let (p, s) = f.memory_planes(size).unwrap();
        // SAFETY: callers pass coordinates inside the frame.
        unsafe {
            let c = p[1].add(y / 2 * s[1] as usize + x / 2 * 2);
            (*p[0].add(y * s[0] as usize + x), *c, *c.add(1))
        }
    }

    #[test]
    fn colours_are_bt709_and_bars_are_black() {
        let (input, output) = ((640, 400), (320, 240));
        // 8:5 into 4:3: 320x200 with 20 rows of black above and below.
        let place = Placement {
            x: 0,
            y: 20,
            width: 320,
            height: 200,
        };
        let pool = FramePool::in_memory(output.0, output.1, 4).unwrap();
        let mut c = CpuConverter::new(input, Layout::Bgrx, output, place).unwrap();
        let mut swapped = CpuConverter::new(input, Layout::Rgbx, output, place).unwrap();
        // With padding at the end of each row, as graphics drivers return it.
        let stride = 640 * 4 + 64;
        // Reference values of BT.709 in limited range.
        for (bgr, want) in [
            ([255, 255, 255], (235, 128, 128)),
            ([0, 0, 0], (16, 128, 128)),
            ([0, 0, 255], (63, 102, 240)),
            ([0, 255, 0], (173, 42, 26)),
            ([255, 0, 0], (32, 240, 118)),
        ] {
            let mut px = vec![0u8; stride * 400];
            for row in px.chunks_exact_mut(stride) {
                for p in row[..640 * 4].as_chunks_mut::<4>().0 {
                    p[..3].copy_from_slice(&bgr);
                }
            }
            let f = pool.get().unwrap();
            c.convert(&px, stride, &f).unwrap();
            let got = at(&f, output, 160, 120);
            for p in px.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
            }
            let f2 = pool.get().unwrap();
            swapped.convert(&px, stride, &f2).unwrap();
            assert_eq!(at(&f2, output, 160, 120), got);
            let close = |a: u8, b: u8| a.abs_diff(b) <= 2;
            assert!(
                close(got.0, want.0) && close(got.1, want.1) && close(got.2, want.2),
                "{bgr:?}: {got:?}, expected {want:?}"
            );
            assert_eq!(at(&f, output, 160, 10), (16, 128, 128));
            assert_eq!(at(&f, output, 160, 230), (16, 128, 128));
        }
        assert!(c.convert(&[0; 100], stride, &pool.get().unwrap()).is_err());
    }

    #[test]
    fn frames_in_use_are_limited_and_reused() {
        let pool = FramePool::in_memory(64, 64, 2).unwrap();
        let (a, b) = (pool.get().unwrap(), pool.get().unwrap());
        assert!(pool.get().is_err());
        drop(a);
        assert!(pool.get().is_ok());
        drop(pool);
        assert!(b.memory_planes((64, 64)).is_some(), "outlives its pool");
    }
}
