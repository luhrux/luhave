//! What can be captured: a display or one window.

use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DISPLAY_DEVICEW, ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW, EnumDisplayMonitors,
    EnumDisplaySettingsW, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MONITORINFOEXW, MonitorFromPoint,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    EDD_GET_DEVICE_INTERFACE_NAME, GetWindowThreadProcessId, IsIconic, IsWindow,
    MONITORINFOF_PRIMARY,
};
use windows::core::{BOOL, PCWSTR};

use crate::{CaptureError, Result};

/// A display to capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    fn info(self) -> Option<MONITORINFOEXW> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: cbSize tells the function which of the two structures this is; a stale handle
        // makes it fail.
        let ok = unsafe { GetMonitorInfoW(self.0, (&raw mut info).cast::<MONITORINFO>()) };
        ok.as_bool().then_some(info)
    }

    /// Size in physical pixels as Windows Graphics Capture sees it (independent of the
    /// calling process's DPI awareness).
    pub fn capture_size(self) -> Result<(u32, u32)> {
        Target::Monitor(self).capture_size()
    }
}

/// One window to capture. The process id guards against Windows reusing the handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    handle: isize,
    pid: u32,
}

impl Window {
    /// `handle` is the numeric value of an `HWND`.
    pub fn new(handle: isize, pid: u32) -> Self {
        Self { handle, pid }
    }

    pub fn pid(self) -> u32 {
        self.pid
    }

    fn hwnd(self) -> HWND {
        HWND(self.handle as *mut _)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Monitor(Monitor),
    Window(Window),
}

impl Target {
    /// Whether the display is still connected or the window still open.
    pub fn exists(self) -> bool {
        match self {
            Self::Monitor(m) => m.info().is_some(),
            Self::Window(w) => {
                let mut pid = 0;
                // SAFETY: both accept any handle value; a stale one leaves pid at 0.
                unsafe {
                    IsWindow(Some(w.hwnd())).as_bool()
                        && GetWindowThreadProcessId(w.hwnd(), Some(&mut pid)) != 0
                        && pid == w.pid
                }
            }
        }
    }

    pub(super) fn capture_item(self) -> Result<GraphicsCaptureItem> {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(CaptureError::win("getting the capture item factory"))?;
        match self {
            // SAFETY: a stale handle makes the call fail.
            Self::Monitor(m) => unsafe { interop.CreateForMonitor(m.0) }
                .map_err(CaptureError::win("creating the display capture item")),
            Self::Window(w) => {
                // SAFETY: accepts any handle value.
                if unsafe { IsIconic(w.hwnd()) }.as_bool() {
                    return Err(CaptureError::Unsupported("the window is minimised".into()));
                }
                // SAFETY: a stale handle makes the call fail.
                unsafe { interop.CreateForWindow(w.hwnd()) }
                    .map_err(CaptureError::win("creating the window capture item"))
            }
        }
    }

    /// Size in physical pixels.
    pub fn capture_size(self) -> Result<(u32, u32)> {
        let s = self
            .capture_item()?
            .Size()
            .map_err(CaptureError::win("reading the size of the picture"))?;
        Ok((s.Width.max(0) as u32, s.Height.max(0) as u32))
    }
}

/// A connected display, for the user to choose from.
#[derive(Debug, Clone)]
pub struct DisplayInfo {
    /// Stays the same when the computer restarts and when other displays come and go.
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
    pub monitor: Monitor,
}

fn text(s: &[u16]) -> String {
    let len = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..len])
}

unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
    // SAFETY: `out` is the Vec passed to EnumDisplayMonitors below, which outlives the call.
    let list = unsafe { &mut *(out.0 as *mut Vec<Monitor>) };
    list.push(Monitor(m));
    true.into()
}

/// Device path and model name of every connected display.
fn model_names() -> Vec<(String, String)> {
    let (mut paths, mut modes) = (0, 0);
    let mut out = Vec::new();
    // SAFETY: the buffers have the sizes passed along; each request has its header filled in.
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes).is_err() {
            return out;
        }
        let mut path_list = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode_list = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let r = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path_list.as_mut_ptr(),
            &mut modes,
            mode_list.as_mut_ptr(),
            None,
        );
        if r.is_err() {
            return out;
        }
        for p in path_list.iter().take(paths as usize) {
            let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: p.targetInfo.adapterId,
                    id: p.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut name.header) == 0 {
                out.push((
                    text(&name.monitorDevicePath),
                    text(&name.monitorFriendlyDeviceName),
                ));
            }
        }
    }
    out
}

/// All connected displays, the primary one first.
pub fn displays() -> Vec<DisplayInfo> {
    let mut monitors: Vec<Monitor> = Vec::new();
    // SAFETY: the callback only runs during this call and the Vec lives longer.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&raw mut monitors as isize),
        )
    };
    let names = model_names();
    let mut out: Vec<DisplayInfo> = monitors
        .into_iter()
        .filter_map(|monitor| {
            let info = monitor.info()?;
            let source = PCWSTR(info.szDevice.as_ptr());
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            let mut mode = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            // SAFETY: `source` is zero-terminated and the structures have their size filled in.
            unsafe {
                let _ = EnumDisplayDevicesW(source, 0, &mut device, EDD_GET_DEVICE_INTERFACE_NAME);
                let _ = EnumDisplaySettingsW(source, ENUM_CURRENT_SETTINGS, &mut mode);
            }
            let path = text(&device.DeviceID);
            let model = names
                .iter()
                .find(|(p, _)| p.eq_ignore_ascii_case(&path))
                .map(|(_, n)| n.clone())
                .filter(|n| !n.is_empty());
            // Remote sessions have no device path.
            let id = if path.is_empty() {
                text(&info.szDevice)
            } else {
                path
            };
            Some(DisplayInfo {
                id,
                name: model.unwrap_or_else(|| "Display".into()),
                width: mode.dmPelsWidth,
                height: mode.dmPelsHeight,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                monitor,
            })
        })
        .collect();
    out.sort_by_key(|d| !d.primary);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_are_listed_once() {
        let list = displays();
        // Build machines without a desktop have none.
        let Some(first) = list.first() else { return };
        assert!(first.primary && first.width > 0 && first.height > 0);
        assert_eq!(first.monitor, Monitor::primary());
        assert!(Target::Monitor(first.monitor).exists());
        for (i, d) in list.iter().enumerate() {
            assert!(!d.id.is_empty() && !d.name.is_empty());
            assert!(!list[..i].iter().any(|o| o.id == d.id), "{}", d.id);
        }
    }

    #[test]
    fn stale_handles_do_not_exist() {
        assert!(!Target::Window(Window::new(0x7fff_fff0, 4)).exists());
        assert!(!Target::Monitor(Monitor(HMONITOR(0x7fff_fff0 as *mut _))).exists());
    }
}
