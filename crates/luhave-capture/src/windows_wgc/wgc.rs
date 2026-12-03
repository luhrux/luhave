//! Windows Graphics Capture session for a display or a window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::core::{IInspectable, Interface, Ref};

use super::{D3dDevice, Target};
use crate::{CaptureError, Result};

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

type OnFrame = Box<dyn Fn(&ID3D11Texture2D, i64) + Send + Sync>;

/// A running capture. Dropping it stops the capture.
pub struct DisplayCapture {
    shared: Arc<Shared>,
    size: (u32, u32),
}

struct Shared {
    device: D3dDevice,
    item: GraphicsCaptureItem,
    options: CaptureOptions,
    on_frame: OnFrame,
    state: Mutex<State>,
    /// The picture has another size and a new session is being opened.
    resizing: AtomicBool,
}

#[derive(Default)]
struct State {
    stopped: bool,
    session: Option<Session>,
}

/// One WGC session. Dropping it ends it; never do that on its own callback thread.
struct Session {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    token: i64,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl Shared {
    fn open(self: &Arc<Self>, size: SizeInt32) -> Result<Session> {
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            self.device.winrt(),
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            POOL_BUFFERS,
            size,
        )
        .map_err(CaptureError::win("creating the capture frame pool"))?;
        let session = pool
            .CreateCaptureSession(&self.item)
            .map_err(CaptureError::win("creating the capture session"))?;

        if let Err(e) = session.SetIsCursorCaptureEnabled(self.options.capture_cursor) {
            tracing::debug!(error = %e, "cursor capture option not available");
        }
        // Windows 11 allows hiding the yellow capture border; Windows 10 always shows it.
        if let Err(e) = session.SetIsBorderRequired(false) {
            tracing::info!(error = %e, "capture border cannot be hidden on this Windows version");
        }
        if let Some(i) = self.options.min_update_interval_100ns
            && let Err(e) = session.SetMinUpdateInterval(TimeSpan { duration: i })
        {
            tracing::debug!(error = %e, "MinUpdateInterval not supported; frames are rate-limited in software");
        }

        // The session is part of `Shared`: a strong reference would keep both alive forever.
        let weak = Arc::downgrade(self);
        let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
            move |sender: Ref<Direct3D11CaptureFramePool>, _| {
                let Some(shared) = weak.upgrade() else {
                    return Ok(());
                };
                let frame = sender.ok()?.TryGetNextFrame()?;
                let content = frame.ContentSize()?;
                if content != size {
                    shared.resize(content);
                    return Ok(());
                }
                let time = frame.SystemRelativeTime()?.duration;
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                // SAFETY: the surface is a DXGI-backed texture; GetInterface returns a new reference.
                let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
                (shared.on_frame)(&texture, time);
                // Return the buffer to WGC promptly; the queued GPU work keeps the texture alive.
                frame.Close()?;
                Ok(())
            },
        );
        let token = pool
            .FrameArrived(&handler)
            .map_err(CaptureError::win("subscribing to capture frames"))?;
        let opened = Session {
            session,
            pool,
            token,
        };
        opened
            .session
            .StartCapture()
            .map_err(CaptureError::win("starting the capture"))?;
        Ok(opened)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The display or window has another size. Enlarging the pool is not enough: the next picture
    /// only comes when something changes, but a new session starts with the current one.
    fn resize(self: &Arc<Self>, size: SizeInt32) {
        if size.Width <= 0 || size.Height <= 0 || self.resizing.swap(true, Ordering::SeqCst) {
            return;
        }
        let shared = self.clone();
        let spawned = std::thread::Builder::new()
            .name("luhave-capture-resize".into())
            .spawn(move || {
                match shared.open(size) {
                    Ok(new) => {
                        tracing::info!(
                            width = size.Width,
                            height = size.Height,
                            "capture size changed"
                        );
                        let mut state = shared.state();
                        let old = if state.stopped {
                            Some(new)
                        } else {
                            state.session.replace(new)
                        };
                        // Ending a session waits for its callback; do not hold the lock meanwhile.
                        drop(state);
                        drop(old);
                        shared.resizing.store(false, Ordering::SeqCst);
                        shared.check_size(size);
                    }
                    // The old session is still there and reports the new size again.
                    Err(e) => {
                        shared.resizing.store(false, Ordering::SeqCst);
                        tracing::error!(error = %e, "could not follow the size change");
                    }
                }
            });
        if let Err(e) = spawned {
            self.resizing.store(false, Ordering::SeqCst);
            tracing::error!(error = %e, "could not follow the size change");
        }
    }

    /// Catch a size change whose only picture arrived while another one was being handled.
    fn check_size(self: &Arc<Self>, size: SizeInt32) {
        if !self.state().stopped
            && let Ok(now) = self.item.Size()
            && now != size
        {
            tracing::debug!(?now, ?size, "the size changed again");
            // Not `resize`: if the item and its pictures disagree, that would never end.
            if let Ok(new) = self.open(now) {
                let mut state = self.state();
                let old = if state.stopped {
                    Some(new)
                } else {
                    state.session.replace(new)
                };
                drop(state);
                drop(old);
            }
        }
    }
}

impl DisplayCapture {
    /// Start capturing `target`. `on_frame(texture, system_relative_time_100ns)` runs on
    /// a WGC worker thread for every new frame and must return quickly (only queue GPU work).
    pub fn start<F>(
        device: &D3dDevice,
        target: Target,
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
        let item = target.capture_item()?;
        let size = item
            .Size()
            .map_err(CaptureError::win("reading the size of the picture"))?;
        let shared = Arc::new(Shared {
            device: device.clone(),
            item,
            options,
            on_frame: Box::new(on_frame),
            state: Mutex::default(),
            resizing: AtomicBool::new(false),
        });
        let session = shared.open(size)?;
        let mut state = shared.state();
        // A size change may already have opened a newer one.
        let unused = match state.session {
            None => state.session.replace(session),
            Some(_) => Some(session),
        };
        drop(state);
        drop(unused);
        tracing::info!(width = size.Width, height = size.Height, gpu = %device.adapter_name(), "capture started");
        Ok(Self {
            shared,
            size: (size.Width.max(0) as u32, size.Height.max(0) as u32),
        })
    }

    /// Size of the picture when capture started.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
}

impl Drop for DisplayCapture {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        state.stopped = true;
        let session = state.session.take();
        drop(state);
        drop(session);
        tracing::info!("capture stopped");
    }
}
