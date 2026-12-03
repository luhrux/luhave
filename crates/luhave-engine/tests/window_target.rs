//! Recording single windows, and going on with another one. Only runs with
//! `LUHAVE_CAPTURE_TESTS=1`, like the tests in `record_display.rs`.
#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use luhave_capture::windows_wgc::Window;
use luhave_engine::{Engine, RecordingSpec, ReplaySpec, Target};
use luhave_media::{Backend, Resolved, probe_all};
use luhave_settings::{EncoderChoice, RecordingProfile, Resolution, default_profiles};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SetWindowPos, ShowWindow, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{HSTRING, w};

unsafe extern "system" fn procedure(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: standard handling on the window's own thread.
    unsafe {
        match msg {
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

/// A window of one colour that never takes the focus.
struct Coloured {
    handle: isize,
    closed: Receiver<()>,
}

impl Coloured {
    fn open(class: &str, bgr: u32, width: i32, height: i32) -> Self {
        let (tx, rx) = channel();
        let (closed_tx, closed) = channel();
        let class = HSTRING::from(class);
        std::thread::spawn(move || {
            // SAFETY: standard window creation and message loop on one thread.
            unsafe {
                let instance = GetModuleHandleW(None).unwrap().into();
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    lpszClassName: windows::core::PCWSTR(class.as_ptr()),
                    hbrBackground: CreateSolidBrush(COLORREF(bgr)),
                    ..Default::default()
                });
                let h = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                    &class,
                    w!("Luhave test"),
                    WS_POPUP,
                    40,
                    40,
                    width,
                    height,
                    None,
                    None,
                    Some(instance),
                    None,
                )
                .unwrap();
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                tx.send(h.0 as isize).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            let _ = closed_tx.send(());
        });
        let handle = rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        Self { handle, closed }
    }

    fn hwnd(&self) -> HWND {
        HWND(self.handle as *mut _)
    }

    fn target(&self) -> Target {
        Target::Window(Window::new(self.handle, std::process::id()))
    }

    fn resize(&self, w: i32, h: i32) {
        // SAFETY: a live window of this process.
        unsafe { SetWindowPos(self.hwnd(), None, 0, 0, w, h, SWP_NOMOVE | SWP_NOACTIVATE) }
            .unwrap();
    }

    fn close(&self) {
        // SAFETY: a live window of this process.
        unsafe { PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
        self.closed.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}

fn tool(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/ffmpeg/sdk/bin")
        .join(name)
}

/// Picture size of a file.
fn size(path: &Path) -> String {
    let out = Command::new(tool("ffprobe.exe"))
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .args(["stream=width,height", "-of", "csv=p=0:s=x"])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// (red, green, blue) of one pixel, `secs` into the file.
fn pixel(path: &Path, secs: f64, x: u32, y: u32) -> [u8; 3] {
    let out = Command::new(tool("ffmpeg.exe"))
        .args(["-v", "error", "-ss", &secs.to_string(), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf"])
        .arg(format!("format=rgb24,crop=1:1:{x}:{y}"))
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    out.stdout
        .get(..3)
        .and_then(|s| s.try_into().ok())
        .unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&out.stderr)))
}

fn close_to(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 12)
}

const RED: [u8; 3] = [220, 20, 20];
const BLUE: [u8; 3] = [20, 20, 220];
const BLACK: [u8; 3] = [0, 0, 0];

/// Packet times (s) of a stream.
fn times(path: &Path, stream: &str) -> Vec<f64> {
    let out = Command::new(tool("ffprobe.exe"))
        .args(["-v", "error", "-select_streams", stream, "-show_entries"])
        .args(["packet=pts_time", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .unwrap();
    let mut t: Vec<f64> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().trim_end_matches(',').parse().ok())
        .collect();
    t.sort_by(f64::total_cmp);
    t
}

fn profile() -> (RecordingProfile, Backend) {
    let software = ["LUHAVE_TEST_SOFTWARE", "LUHAVE_NO_GPU"]
        .iter()
        .any(|v| std::env::var_os(v).is_some());
    let mut profile = default_profiles().remove(0);
    profile.video.resolution = Resolution::Native;
    if software {
        profile.video.encoder = EncoderChoice::Software;
    }
    let Resolved::Ok { backend, .. } =
        probe_all().resolve(profile.video.codec, profile.video.encoder)
    else {
        panic!("no encoder")
    };
    (profile, backend)
}

/// What happens during a pause is not in the file, and the file plays on without a gap.
#[test]
fn pauses_are_left_out() {
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() {
        return;
    }
    let (mut profile, backend) = profile();
    // Going on must not have to wait for the next regular keyframe.
    profile.video.keyframe_interval_ms = 60_000;
    for b_frames in [None, Some(2)] {
        if b_frames.is_some() && backend != Backend::Nvenc {
            continue;
        }
        profile.video.advanced.b_frames = b_frames;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("paused.mp4");
        let red = Coloured::open("LuhavePauseRed", 0x14_14_dc, 640, 400);
        let engine = Engine::new();
        assert!(engine.set_recording_paused(true).is_err());
        engine
            .start_recording(RecordingSpec {
                target: red.target(),
                output: out.clone(),
                profile: profile.clone(),
                backend,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        engine.set_recording_paused(true).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        // Blue is only there during the pause.
        let blue = Coloured::open("LuhavePauseBlue", 0xdc_14_14, 640, 400);
        engine.retarget(red.target(), blue.target()).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        engine.retarget(blue.target(), red.target()).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        engine.set_recording_paused(false).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let s = engine.stop_recording().unwrap();
        red.close();
        blue.close();

        let (video, audio) = (times(&out, "v"), times(&out, "a:0"));
        println!(
            "{} pictures, {} sound packets, {s:?}",
            video.len(),
            audio.len()
        );
        assert_eq!(video.len() as u64, s.encoded_frames);
        // 3 s without the pause of 2.6 s.
        assert!((2.9..3.2).contains(&s.duration_secs), "{}", s.duration_secs);
        for w in video.windows(2) {
            assert!(
                (w[1] - w[0] - 1.0 / 60.0).abs() < 0.001,
                "{w:?}, {b_frames:?}"
            );
        }
        for w in audio.windows(2) {
            assert!((w[1] - w[0] - 1024.0 / 48e3).abs() < 0.001, "{w:?}");
        }
        let end = |t: &[f64]| *t.last().unwrap();
        assert!((end(&video) - end(&audio)).abs() < 0.4);
        let mut t = 0.1;
        while t < end(&video) {
            let got = pixel(&out, t, 320, 200);
            assert!(close_to(got, RED), "{t}: {got:?}");
            t += 0.2;
        }
        let errors = Command::new(tool("ffmpeg.exe"))
            .args(["-v", "error", "-i"])
            .arg(&out)
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&errors.stderr), "");
    }
}

#[test]
fn records_a_window_and_goes_on_with_another() {
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() {
        return;
    }
    let (profile, backend) = profile();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("window.mp4");

    let red = Coloured::open("LuhaveRed", 0x14_14_dc, 640, 400);
    let engine = Engine::new();
    engine
        .start_recording(RecordingSpec {
            target: red.target(),
            output: out.clone(),
            profile: profile.clone(),
            backend,
        })
        .unwrap();
    assert_eq!(engine.recording_target(), Some(red.target()));
    // The replay buffer records something else at the same time.
    let blue = Coloured::open("LuhaveBlue", 0xdc_14_14, 640, 480);
    engine
        .start_replay(ReplaySpec {
            target: blue.target(),
            profile: profile.clone(),
            backend,
            duration_secs: 30,
            max_memory_bytes: 64 << 20,
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    // Half as wide: 320x400 in the middle of 640x400.
    red.resize(320, 400);
    std::thread::sleep(Duration::from_millis(1500));
    let gone = red.target();
    red.close();
    assert!(!gone.exists() && blue.target().exists());
    assert!(gone.capture_size().is_err());
    std::thread::sleep(Duration::from_millis(1000));
    engine.retarget(gone, blue.target()).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let replay = dir.path().join("replay.mp4");
    engine
        .save_replay(30.0, replay.clone())
        .unwrap()
        .join()
        .unwrap()
        .unwrap();
    let s = engine.stop_recording().unwrap();
    assert_eq!(engine.recording_target(), None);
    assert_eq!(engine.replay_target(), Some(blue.target()));
    engine.stop_replay().unwrap();
    blue.close();

    assert_eq!(size(&out), "640x400");
    assert_eq!(size(&replay), "640x480");
    assert_eq!((s.convert_errors, s.dropped_pool_exhausted), (0, 0));
    let end = s.encoded_frames as f64 / f64::from(s.fps);
    for (what, t, x, want) in [
        ("whole window", 0.7, 40, RED),
        ("narrow window, side", 2.6, 40, BLACK),
        ("narrow window, middle", 2.6, 320, RED),
        ("closed window", 3.4, 320, RED),
        ("other window", end - 0.3, 320, BLUE),
    ] {
        let got = pixel(&out, t, x, 200);
        assert!(close_to(got, want), "{what}: {got:?}, expected {want:?}");
    }
    assert!(close_to(pixel(&replay, 1.0, 320, 240), BLUE));
}
