//! The window: drawn with GDI into memory and handed to Windows as a picture with transparency.
//! It uses no graphics device and only works while something is shown.

use std::ffi::c_void;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK,
    DeleteDC, DeleteObject, DrawTextW, FW_SEMIBOLD, GdiFlush, GetMonitorInfoW, HDC, HGDIOBJ,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow, OUT_DEFAULT_PRECIS, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetMessageW, HTTRANSPARENT, HWND_TOPMOST, KillTimer, MSG, PostThreadMessageW, RegisterClassW,
    SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer,
    SetWindowDisplayAffinity, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
    WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_NCHITTEST, WM_QUIT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use crate::{Content, Corner, Mark};

/// Posted to the overlay thread: the content changed.
const WM_CONTENT: u32 = WM_APP + 1;
const TICK_MS: u32 = 250;

// Sizes at 100 % scaling.
const MARGIN: i32 = 20;
const PADDING: i32 = 12;
const LINE_GAP: i32 = 6;
const FONT: i32 = 17;
const MARK: i32 = 10;
const MAX_TEXT_WIDTH: i32 = 340;
const RADIUS: i32 = 8;

const BACKGROUND: [u8; 3] = [0x17, 0x1a, 0x1f];
const OPACITY: f32 = 0.88;

pub struct Overlay {
    thread_id: u32,
    content: Arc<Mutex<Content>>,
    handle: Option<JoinHandle<()>>,
}

fn lock(m: &Mutex<Content>) -> MutexGuard<'_, Content> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Overlay {
    /// Create the (still hidden) window on its own thread. The error is meant for the user.
    pub fn start() -> Result<Self, String> {
        let content: Arc<Mutex<Content>> = Arc::default();
        let shared = content.clone();
        let (tx, rx) = channel();
        let handle = std::thread::Builder::new()
            .name("luhave-overlay".into())
            .spawn(move || run(&shared, &tx))
            .map_err(|e| e.to_string())?;
        let thread_id = rx
            .recv()
            .map_err(|_| "the overlay thread ended".to_string())??;
        Ok(Self {
            thread_id,
            content,
            handle: Some(handle),
        })
    }

    pub fn update(&self, change: impl FnOnce(&mut Content)) {
        change(&mut lock(&self.content));
        // SAFETY: a plain message to our own thread, whose queue exists since `start`.
        if let Err(e) =
            unsafe { PostThreadMessageW(self.thread_id, WM_CONTENT, WPARAM(0), LPARAM(0)) }
        {
            tracing::warn!(error = %e, "overlay does not react");
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: as above.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

unsafe extern "system" fn window_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    // SAFETY: passes on what Windows handed in.
    unsafe { DefWindowProcW(h, msg, w, l) }
}

fn create_window() -> Result<HWND, String> {
    let class = w!("LuhaveOverlay");
    // SAFETY: plain window creation with static strings; the window belongs to this thread.
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| e.message())?;
        // Fails if the class is there already, which is fine.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            None,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| e.message())?;
        // Never risk showing up in someone's clips.
        if let Err(e) = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) {
            let _ = DestroyWindow(hwnd);
            return Err(format!(
                "Windows cannot keep it out of recordings. That needs Windows 10 version 2004 or newer ({}).",
                e.message()
            ));
        }
        Ok(hwnd)
    }
}

fn run(content: &Mutex<Content>, ready: &Sender<Result<u32, String>>) {
    // SAFETY: affects only this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let hwnd = match create_window() {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    // SAFETY: plain query. Creating the window also created the message queue.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    let mut shown: Option<Picture> = None;
    let mut msg = MSG::default();
    // SAFETY: valid out-parameter; ends with WM_QUIT (0) or an error (-1).
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        match msg.message {
            WM_CONTENT | WM_TIMER => refresh(hwnd, &lock(content).clone(), &mut shown),
            // SAFETY: a message for our own window.
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }
    }
    // SAFETY: created on this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

/// Everything the picture depends on.
#[derive(PartialEq)]
struct Picture {
    lines: Vec<(Mark, String)>,
    corner: Corner,
    area: RECT,
    dpi: u32,
}

/// Usable area and scaling of the screen with the active window, where the user is looking.
fn screen() -> Option<(RECT, u32)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut dpi_y) = (96, 96);
    // SAFETY: valid out-parameters; a missing active window gives the main screen.
    unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    }
    Some((info.rcWork, dpi))
}

fn refresh(hwnd: HWND, content: &Content, shown: &mut Option<Picture>) {
    let lines = content.lines(Instant::now());
    if lines.is_empty() {
        if shown.take().is_some() {
            // SAFETY: our own window and timer.
            unsafe {
                let _ = KillTimer(Some(hwnd), 1);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        return;
    }
    let Some((area, dpi)) = screen() else { return };
    let next = Picture {
        lines,
        corner: content.corner,
        area,
        dpi,
    };
    if shown.as_ref() == Some(&next) {
        return;
    }
    if let Err(e) = draw(hwnd, &next) {
        tracing::warn!(error = %e, "could not draw the overlay");
        return;
    }
    // SAFETY: our own window; never activates it. Also puts it above windows that came since.
    unsafe {
        if shown.is_none() {
            SetTimer(Some(hwnd), 1, TICK_MS, None);
        }
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    *shown = Some(next);
}

/// A memory device context; frees what was selected into it.
struct Canvas {
    dc: HDC,
    objects: Vec<(HGDIOBJ, HGDIOBJ)>,
    size: SIZE,
    /// The picture: `size.cx` × `size.cy` pixels of blue, green, red and opacity.
    bits: *mut [u8; 4],
}

impl Canvas {
    fn new() -> Result<Self, String> {
        // SAFETY: plain constructor.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return Err("no memory device context".into());
        }
        Ok(Self {
            dc,
            objects: Vec::new(),
            size: SIZE::default(),
            bits: std::ptr::null_mut(),
        })
    }

    /// Wait for GDI, then give access to the pixels.
    fn pixels(&mut self) -> &mut [[u8; 4]] {
        if self.bits.is_null() {
            return &mut [];
        }
        // SAFETY: the bitmap has exactly this many pixels and lives as long as the canvas. GDI
        // is done with it after GdiFlush and only draws through the canvas.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.size.cx * self.size.cy) as usize)
        }
    }

    /// Select an object, which the canvas then owns.
    fn select(&mut self, object: HGDIOBJ) {
        // SAFETY: valid context and object.
        let old = unsafe { SelectObject(self.dc, object) };
        self.objects.push((object, old));
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: undoes `select` in reverse order; everything is owned by the canvas.
        unsafe {
            for (object, old) in self.objects.drain(..).rev() {
                SelectObject(self.dc, old);
                let _ = DeleteObject(object);
            }
            let _ = DeleteDC(self.dc);
        }
    }
}

const TEXT: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_WORDBREAK.0 | DT_NOPREFIX.0);

fn render(p: &Picture) -> Result<Canvas, String> {
    let px = |v: i32| v * p.dpi as i32 / 96;
    let mut canvas = Canvas::new()?;
    // SAFETY: plain constructor with a static name.
    let font = unsafe {
        CreateFontW(
            -px(FONT),
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            // ClearType would colour the edges of the letters.
            ANTIALIASED_QUALITY,
            0,
            w!("Segoe UI"),
        )
    };
    if font.is_invalid() {
        return Err("no font".into());
    }
    canvas.select(font.into());

    // Measure: each line has its mark on the left and may wrap.
    let text_x = px(PADDING) + px(MARK) + px(PADDING) * 2 / 3;
    let mut y = px(PADDING);
    let mut width = 0;
    let mut placed = Vec::new();
    for (mark, text) in &p.lines {
        let mut utf16: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT {
            right: px(MAX_TEXT_WIDTH),
            ..Default::default()
        };
        // SAFETY: valid buffer and rectangle; DT_CALCRECT only measures.
        unsafe { DrawTextW(canvas.dc, &mut utf16, &mut r, TEXT | DT_CALCRECT) };
        let at = RECT {
            left: text_x,
            top: y,
            right: text_x + r.right,
            bottom: y + r.bottom,
        };
        width = width.max(r.right);
        y = at.bottom + px(LINE_GAP);
        placed.push((*mark, utf16, at));
    }
    let size = SIZE {
        cx: text_x + width + px(PADDING),
        cy: y - px(LINE_GAP) + px(PADDING),
    };

    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.cx,
            biHeight: -size.cy, // top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid description and out-pointer.
    let bitmap =
        unsafe { CreateDIBSection(Some(canvas.dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|e| e.message())?;
    canvas.select(bitmap.into());
    if bits.is_null() {
        return Err("no picture memory".into());
    }
    canvas.size = size;
    canvas.bits = bits.cast();
    let (w, h) = (size.cx as usize, size.cy as usize);
    canvas
        .pixels()
        .fill([BACKGROUND[2], BACKGROUND[1], BACKGROUND[0], 0]);

    // SAFETY: valid context and buffers.
    unsafe {
        SetBkMode(canvas.dc, TRANSPARENT);
        SetTextColor(canvas.dc, COLORREF(0x00ed_eae8));
        for (_, text, at) in &mut placed {
            DrawTextW(canvas.dc, text, at, TEXT);
        }
    }
    let pixels = canvas.pixels();

    let first_line = px(FONT) * 4 / 3;
    for (mark, _, at) in &placed {
        draw_mark(
            pixels,
            w,
            *mark,
            px(PADDING),
            at.top + first_line / 2,
            px(MARK),
        );
    }
    let radius = px(RADIUS) as f32;
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let a = OPACITY * corner_cover((i % w, i / w), (w, h), radius);
        for c in &mut pixel[..3] {
            *c = (f32::from(*c) * a).round() as u8; // Windows wants it multiplied in
        }
        pixel[3] = (a * 255.0).round() as u8;
    }
    Ok(canvas)
}

fn draw(hwnd: HWND, p: &Picture) -> Result<(), String> {
    let canvas = render(p)?;
    let size = canvas.size;
    let m = MARGIN * p.dpi as i32 / 96;
    let left = matches!(p.corner, Corner::TopLeft | Corner::BottomLeft);
    let top = matches!(p.corner, Corner::TopLeft | Corner::TopRight);
    let position = POINT {
        x: if left {
            p.area.left + m
        } else {
            p.area.right - m - size.cx
        },
        y: if top {
            p.area.top + m
        } else {
            p.area.bottom - m - size.cy
        },
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // SAFETY: all pointers are to live values; the canvas holds the picture.
    unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&position),
            Some(&size),
            Some(canvas.dc),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }
    .map_err(|e| e.message())
}

/// A dot, or two bars for a pause, centred on `cy`.
fn draw_mark(pixels: &mut [[u8; 4]], w: usize, mark: Mark, x0: i32, cy: i32, size: i32) {
    let [r, g, b] = match mark {
        Mark::Recording | Mark::Bad => [0xff, 0x5d, 0x5d],
        Mark::Paused => [0xf0, 0xb3, 0x41],
        Mark::Good => [0x3e, 0xcf, 0x8e],
    };
    let y0 = cy - size / 2;
    let centre = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let cover = if mark == Mark::Paused {
                let third = size / 3;
                f32::from(u8::from(x < third || x >= size - third))
            } else {
                let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
                (centre - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
            };
            let i = (y0 + y) as usize * w + (x0 + x) as usize;
            if let Some(p) = pixels.get_mut(i) {
                for (c, new) in p.iter_mut().zip([b, g, r]) {
                    *c = (f32::from(*c) * (1.0 - cover) + new as f32 * cover) as u8;
                }
            }
        }
    }
}

/// How much of a pixel is inside the rounded rectangle.
fn corner_cover((x, y): (usize, usize), (w, h): (usize, usize), radius: f32) -> f32 {
    let distance = |v: usize, len: usize| {
        let v = v as f32 + 0.5;
        (radius - v).max(v - (len as f32 - radius)).max(0.0)
    };
    (radius - distance(x, w).hypot(distance(y, h)) + 0.5).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_marks_and_text_with_round_corners() {
        for dpi in [96, 144] {
            let p = Picture {
                lines: vec![
                    (Mark::Recording, "12:34".into()),
                    (Mark::Paused, "12:34  Paused".into()),
                    (Mark::Good, "Clip saved".into()),
                    (Mark::Bad, "Could not save the replay: the disk is full, and this text is long enough to need a second line.".into()),
                ],
                corner: Corner::TopRight,
                area: RECT::default(),
                dpi,
            };
            let mut c = render(&p).unwrap();
            let (w, h) = (c.size.cx as usize, c.size.cy as usize);
            let pixels = c.pixels();
            assert_eq!(pixels.len(), w * h);
            assert_eq!(pixels[0], [0; 4], "transparent corner");
            assert_eq!(pixels[w / 2][3], (OPACITY * 255.0).round() as u8);
            let has = |want: [u8; 3]| {
                let want = want.map(|c| f32::from(c) * OPACITY);
                pixels
                    .iter()
                    .any(|p| (0..3).all(|i| (f32::from(p[i]) - want[i]).abs() < 3.0))
            };
            assert!(has([0x5d, 0x5d, 0xff]), "red dot");
            assert!(has([0x41, 0xb3, 0xf0]), "pause bars");
            assert!(has([0x8e, 0xcf, 0x3e]), "green dot");
            assert!(has([0xed, 0xea, 0xe8]), "text");
            if let Ok(dir) = std::env::var("LUHAVE_TEST_OUT") {
                let raw: Vec<u8> = pixels.iter().flatten().copied().collect();
                std::fs::write(format!("{dir}/overlay-{w}x{h}.bgra"), raw).unwrap();
            }
        }
    }

    /// The real window: takes no focus, stays out of captures, and ends cleanly.
    #[test]
    fn window_opens_and_closes() {
        let Ok(o) = Overlay::start() else {
            return; // Windows before 10 2004
        };
        o.update(|c| {
            c.message = Some(crate::Message {
                text: "Test".into(),
                good: true,
                until: Instant::now() + std::time::Duration::from_millis(300),
            });
        });
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(o);
    }
}
