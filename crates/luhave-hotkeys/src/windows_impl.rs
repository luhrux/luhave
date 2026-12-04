//! `RegisterHotKey` service on its own message-loop thread.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, HKL, HOT_KEY_MODIFIERS, MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK_EX, MOD_ALT,
    MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, MapVirtualKeyExW, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, MB_ICONHAND, MB_OK, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetTimer, WM_APP, WM_HOTKEY, WM_QUIT, WM_TIMER,
};

use crate::{Binding, HotkeyError, Registration, virtual_key};

/// Posted to the hotkey thread: apply the pending binding request.
const WM_APPLY: u32 = WM_APP + 1;

/// How often to look whether the keyboard layout was changed, in ms. Windows tells only windows.
const LAYOUT_CHECK: u32 = 1000;

/// The keyboard layout of the window in front, which is the one Windows looks up shortcuts in. The
/// last one if there is no such window.
fn layout() -> HKL {
    static LAST: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    // SAFETY: plain queries; a window that is gone has no thread.
    let front = unsafe {
        match GetWindowThreadProcessId(GetForegroundWindow(), None) {
            0 => HKL::default(),
            thread => GetKeyboardLayout(thread),
        }
    };
    if !front.0.is_null() {
        LAST.store(front.0, Ordering::Relaxed);
        return front;
    }
    let last = LAST.load(Ordering::Relaxed);
    if last.is_null() {
        // SAFETY: as above; 0 is this thread.
        return unsafe { GetKeyboardLayout(0) };
    }
    HKL(last)
}

/// The virtual key at a place on the keyboard.
fn key_at(scan_code: u8, layout: HKL) -> Option<u32> {
    // SAFETY: plain query.
    match unsafe { MapVirtualKeyExW(scan_code.into(), MAPVK_VSC_TO_VK_EX, Some(layout)) } {
        0 => None,
        vk => Some(vk),
    }
}

fn printed(scan_code: u8, layout: HKL) -> Option<char> {
    let vk = key_at(scan_code, layout)?;
    // SAFETY: plain query.
    let c = unsafe { MapVirtualKeyExW(vk, MAPVK_VK_TO_CHAR, Some(layout)) };
    // The highest bit marks accents that wait for a letter.
    char::from_u32(c & 0xffff).filter(|c| *c != '\0')
}

/// What is printed on the keys whose names in the settings are those of a US keyboard.
pub fn key_labels() -> HashMap<String, String> {
    let layout = layout();
    crate::labels(|code| printed(code, layout))
}

type Request = (Vec<Binding>, Sender<Vec<(&'static str, Registration)>>);

pub struct HotkeyService {
    thread_id: u32,
    pending: Arc<Mutex<Option<Request>>>,
    handle: Option<JoinHandle<()>>,
}

impl HotkeyService {
    /// Start the hotkey thread. `on_hotkey(action)` runs on that thread for every press and
    /// must return quickly (hand work off to another thread). So must `on_change()`: the keyboard
    /// layout is another one, and the bindings must be set again.
    pub fn start(
        on_hotkey: impl Fn(&'static str) + Send + 'static,
        on_change: impl Fn() + Send + 'static,
    ) -> Result<Self, HotkeyError> {
        let pending: Arc<Mutex<Option<Request>>> = Arc::default();
        let thread_pending = pending.clone();
        let (ready_tx, ready_rx) = channel::<u32>();
        let handle = std::thread::Builder::new()
            .name("luhave-hotkeys".into())
            .spawn(move || run(on_hotkey, on_change, thread_pending, ready_tx))
            .map_err(|e| HotkeyError::Start(e.to_string()))?;
        let thread_id = ready_rx
            .recv()
            .map_err(|_| HotkeyError::Start("hotkey thread exited".into()))?;
        Ok(Self {
            thread_id,
            pending,
            handle: Some(handle),
        })
    }

    /// Replace all bindings. Returns the registration outcome per action, in order.
    pub fn set_bindings(
        &self,
        bindings: Vec<Binding>,
    ) -> Result<Vec<(&'static str, Registration)>, HotkeyError> {
        let (tx, rx) = channel();
        *self.pending.lock().unwrap_or_else(|p| p.into_inner()) = Some((bindings, tx));
        // SAFETY: posting a plain message to our own thread's queue.
        unsafe { PostThreadMessageW(self.thread_id, WM_APPLY, WPARAM(0), LPARAM(0)) }
            .map_err(|_| HotkeyError::NotRunning)?;
        rx.recv().map_err(|_| HotkeyError::NotRunning)
    }
}

impl Drop for HotkeyService {
    fn drop(&mut self) {
        // SAFETY: as above.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn modifiers(h: &luhave_settings::Hotkey) -> HOT_KEY_MODIFIERS {
    // MOD_NOREPEAT: holding the keys down fires once, not repeatedly.
    let mut m = MOD_NOREPEAT;
    if h.modifiers.ctrl {
        m |= MOD_CONTROL;
    }
    if h.modifiers.alt {
        m |= MOD_ALT;
    }
    if h.modifiers.shift {
        m |= MOD_SHIFT;
    }
    if h.modifiers.super_key {
        m |= MOD_WIN;
    }
    m
}

fn run(
    on_hotkey: impl Fn(&'static str),
    on_change: impl Fn(),
    pending: Arc<Mutex<Option<Request>>>,
    ready: Sender<u32>,
) {
    let mut msg = MSG::default();
    // SAFETY: creates this thread's message queue before anyone posts to it.
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }
    // SAFETY: plain query.
    let _ = ready.send(unsafe { GetCurrentThreadId() });

    let mut current = layout();
    // SAFETY: a timer of this thread without a callback; it ends with the thread.
    if unsafe { SetTimer(None, 0, LAYOUT_CHECK, None) } == 0 {
        tracing::warn!("changes of the keyboard layout will not be noticed");
    }

    let mut registered: HashMap<i32, &'static str> = HashMap::new();
    let unregister_all = |registered: &mut HashMap<i32, &'static str>| {
        for id in registered.keys() {
            // SAFETY: ids were registered on this thread.
            let _ = unsafe { UnregisterHotKey(None, *id) };
        }
        registered.clear();
    };

    loop {
        // SAFETY: msg is a valid out-parameter; thread messages only (hwnd None).
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break; // WM_QUIT (0) or error (-1)
        }
        match msg.message {
            WM_HOTKEY => {
                if let Some(action) = registered.get(&(msg.wParam.0 as i32)) {
                    tracing::debug!(action, "hotkey pressed");
                    on_hotkey(action);
                }
            }
            WM_TIMER => {
                let now = layout();
                if now != current {
                    tracing::info!(layout = ?now.0, "other keyboard layout");
                    current = now;
                    on_change();
                }
            }
            WM_APPLY => {
                let Some((bindings, reply)) =
                    pending.lock().unwrap_or_else(|p| p.into_inner()).take()
                else {
                    continue;
                };
                unregister_all(&mut registered);
                current = layout();
                let mut results = Vec::with_capacity(bindings.len());
                for (i, b) in bindings.into_iter().enumerate() {
                    let id = i as i32 + 1;
                    let outcome = match virtual_key(&b.hotkey.key, |c| key_at(c, current)) {
                        None => Registration::Failed(
                            "Your keyboard layout does not have this key.".into(),
                        ),
                        // SAFETY: registering a thread hotkey with a valid id/vk.
                        Some(vk) => match unsafe {
                            RegisterHotKey(None, id, modifiers(&b.hotkey), vk)
                        } {
                            Ok(()) => {
                                registered.insert(id, b.action);
                                Registration::Active
                            }
                            Err(e) if e.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() => {
                                Registration::InUse
                            }
                            Err(e) => Registration::Failed(e.message()),
                        },
                    };
                    tracing::info!(action = b.action, hotkey = %b.hotkey, ?outcome, "hotkey registration");
                    results.push((b.action, outcome));
                }
                let _ = reply.send(results);
            }
            _ => {}
        }
    }
    unregister_all(&mut registered);
}

/// Short system sound confirming a hotkey action (useful while a game has focus).
pub fn feedback_sound(success: bool) {
    let kind = if success { MB_OK } else { MB_ICONHAND };
    // SAFETY: plays an asynchronous system sound; no pointers.
    let _ = unsafe { MessageBeep(kind) };
}
