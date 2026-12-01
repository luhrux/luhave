//! Windows Graphics Capture session for a monitor.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{IInspectable, Interface, Ref};

use super::D3dDevice;
use crate::{CaptureError, Result};

/// A display to capture.
#[derive(Debug, Clone, Copy)]
pub struct Monitor(HMONITOR);

// SAFETY: an HMONITOR is a plain handle value, valid from any thread.
unsafe impl Send for Monitor {}
// SAFETY: see above.
unsafe impl Sync for Monitor {}

impl Monitor {
    /// The primary display.
    pub fn primary() -> Self {
        // SAFETY: no pointers involved; always returns a monitor with DEFAULTTOPRIMARY.
        Self(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
    }

    fn capture_item(self) -> Result<GraphicsCaptureItem> {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(CaptureError::win("getting the capture item factory"))?;
        // SAFETY: the monitor handle comes from MonitorFromPoint/enumeration.
        unsafe { interop.CreateForMonitor(self.0) }
            .map_err(CaptureError::win("creating the display capture item"))
    }

    /// Size in physical pixels as Windows Graphics Capture sees it (independent of the
    /// calling process's DPI awareness).
    pub fn capture_size(self) -> Result<(u32, u32)> {
        let s = self
            .capture_item()?
            .Size()
            .map_err(CaptureError::win("reading the display size"))?;
        Ok((s.Width.max(0) as u32, s.Height.max(0) as u32))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CaptureOptions {
    pub capture_cursor: bool,
    /// Ask WGC not to deliver frames more often than this (100 ns units). Only honoured on
    /// Windows 11 24H2+; older systems deliver at the display refresh rate.
    pub min_update_interval_100ns: Option<i64>,
}

/// Number of buffers in the WGC frame pool. Frames are released right after the GPU
/// conversion is queued, so two are enough.
const POOL_BUFFERS: i32 = 2;

/// A running capture. Dropping it stops the capture.
pub struct DisplayCapture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    token: i64,
    width: u32,
    height: u32,
}

impl DisplayCapture {
    /// Start capturing `monitor`. `on_frame(texture, system_relative_time_100ns)` runs on
    /// a WGC worker thread for every new frame and must return quickly (only queue GPU work).
    pub fn start<F>(
        device: &D3dDevice,
        monitor: Monitor,
        options: CaptureOptions,
        on_frame: F,
    ) -> Result<Self>
    where
        F: Fn(&ID3D11Texture2D, i64) + Send + Sync + 'static,
    {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err(CaptureError::Unsupported(
                "Windows Graphics Capture is not available (Windows 10 1903 or newer is required)"
                    .into(),
            ));
        }
        let item = monitor.capture_item()?;
        let size = item
            .Size()
            .map_err(CaptureError::win("reading the display size"))?;

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            POOL_BUFFERS,
            size,
        )
        .map_err(CaptureError::win("creating the capture frame pool"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(CaptureError::win("creating the capture session"))?;

        if let Err(e) = session.SetIsCursorCaptureEnabled(options.capture_cursor) {
            tracing::debug!(error = %e, "cursor capture option not available");
        }
        // Windows 11 allows hiding the yellow capture border; Windows 10 always shows it.
        if let Err(e) = session.SetIsBorderRequired(false) {
            tracing::info!(error = %e, "capture border cannot be hidden on this Windows version");
        }
        if let Some(i) = options.min_update_interval_100ns
            && let Err(e) = session.SetMinUpdateInterval(TimeSpan { duration: i })
        {
            tracing::debug!(error = %e, "MinUpdateInterval not supported; frames are rate-limited in software");
        }

        // Track the pool size so it can be recreated when the display mode changes.
        let pool_size = Arc::new(AtomicI64::new(pack(size)));
        let dev = device.clone();
        let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
            move |sender: Ref<Direct3D11CaptureFramePool>, _| {
                let pool = sender.ok()?;
                let frame = pool.TryGetNextFrame()?;
                let content = frame.ContentSize()?;
                if pack(content) != pool_size.load(Ordering::Relaxed) {
                    // Display resolution changed: resize the pool; the next frames have the new size.
                    pool_size.store(pack(content), Ordering::Relaxed);
                    pool.Recreate(
                        dev.winrt(),
                        DirectXPixelFormat::B8G8R8A8UIntNormalized,
                        POOL_BUFFERS,
                        content,
                    )?;
                    tracing::info!(
                        width = content.Width,
                        height = content.Height,
                        "capture size changed"
                    );
                    return Ok(());
                }
                let time = frame.SystemRelativeTime()?.duration;
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                // SAFETY: the surface is a DXGI-backed texture; GetInterface returns a new reference.
                let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
                on_frame(&texture, time);
                // Return the buffer to WGC promptly; the queued GPU work keeps the texture alive.
                frame.Close()?;
                Ok(())
            },
        );
        let token = pool
            .FrameArrived(&handler)
            .map_err(CaptureError::win("subscribing to capture frames"))?;
        session
            .StartCapture()
            .map_err(CaptureError::win("starting the capture"))?;
        tracing::info!(width = size.Width, height = size.Height, gpu = %device.adapter_name(), "display capture started");

        Ok(Self {
            session,
            pool,
            token,
            width: size.Width.max(0) as u32,
            height: size.Height.max(0) as u32,
        })
    }

    /// Size of the captured display when capture started.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

fn pack(s: SizeInt32) -> i64 {
    (i64::from(s.Width) << 32) | i64::from(s.Height as u32)
}

impl Drop for DisplayCapture {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
        tracing::info!("display capture stopped");
    }
}
