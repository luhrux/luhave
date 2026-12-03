//! Open windows and the names of the programs that own them.

use std::collections::HashMap;
use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetForegroundWindow, GetWindow, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

use crate::{App, ScanError, Window};

/// Smaller windows are tooltips, overlays and tray helpers.
const MIN_SIZE: (i32, i32) = (320, 240);

unsafe extern "system" fn collect(hwnd: HWND, out: LPARAM) -> BOOL {
    // SAFETY: `out` is the Vec passed to EnumWindows below, which outlives the enumeration.
    let list = unsafe { &mut *(out.0 as *mut Vec<HWND>) };
    list.push(hwnd);
    true.into()
}

fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: any window handle is allowed; a stale one leaves pid at 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// Size of a main window large enough to play in (0 if minimised). `None` for other windows.
fn candidate_area(hwnd: HWND) -> Option<i64> {
    // SAFETY: read-only queries that fail cleanly for stale handles.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid())
        {
            return None;
        }
        if IsIconic(hwnd).as_bool() {
            return Some(0);
        }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        (w >= MIN_SIZE.0 && h >= MIN_SIZE.1).then(|| i64::from(w) * i64::from(h))
    }
}

fn title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: for other processes this reads the title the system keeps; the program itself is
    // not asked, so a hanging program cannot block this.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)])
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: the attribute is a u32 and the size matches.
    let r = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    r.is_ok() && cloaked != 0
}

/// Full path of a program. The requested right only allows reading basic facts (no memory
/// access) and is also granted for programs running as administrator.
fn process_path(pid: u32) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: the handle is closed on every path; buffer and length match.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let r =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]).into())
}

/// File names of all processes, for those whose path could not be read.
fn process_names() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    // SAFETY: standard snapshot iteration; dwSize is set and the handle is closed.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&e.szExeFile[..len]);
            out.insert(e.th32ProcessID, name);
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

pub fn scan() -> Result<Vec<App>, ScanError> {
    let mut windows: Vec<HWND> = Vec::with_capacity(256);
    // SAFETY: the callback only runs during this call and the Vec lives longer.
    unsafe { EnumWindows(Some(collect), LPARAM(&raw mut windows as isize)) }
        .map_err(|e| ScanError::System(e.to_string()))?;
    // SAFETY: no preconditions.
    let front = pid_of(unsafe { GetForegroundWindow() });

    let mut apps: Vec<App> = Vec::new();
    for hwnd in windows {
        let Some(area) = candidate_area(hwnd) else {
            continue;
        };
        let pid = pid_of(hwnd);
        if pid == 0 {
            continue;
        }
        let window = Window {
            handle: hwnd.0 as isize,
            title: title(hwnd),
            area,
            cloaked: is_cloaked(hwnd),
        };
        if let Some(a) = apps.iter_mut().find(|a| a.pid == pid) {
            a.windows.push(window);
            continue;
        }
        let path = process_path(pid);
        let executable = path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        apps.push(App {
            pid,
            executable,
            path,
            windows: vec![window],
            foreground: pid == front,
        });
    }
    if apps.iter().any(|a| a.executable.is_empty()) {
        let names = process_names();
        for a in apps.iter_mut().filter(|a| a.executable.is_empty()) {
            a.executable = names.get(&a.pid).cloned().unwrap_or_default();
        }
        apps.retain(|a| !a.executable.is_empty());
    }
    Ok(apps)
}
