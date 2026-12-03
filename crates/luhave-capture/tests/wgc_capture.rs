//! Real capture tests. They need an interactive Windows desktop, so they only run with
//! `LUHAVE_CAPTURE_TESTS=1` (they pass trivially otherwise, e.g. on headless CI).
#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use luhave_capture::{CaptureOptions, D3dDevice, DisplayCapture, Monitor, Target};

fn enabled() -> bool {
    std::env::var_os("LUHAVE_CAPTURE_TESTS").is_some()
}

#[test]
fn captures_primary_display_frames() {
    if !enabled() {
        return;
    }
    let device = D3dDevice::new().expect("D3D11 device");
    let frames: Arc<Mutex<Vec<(u32, u32, i64)>>> = Arc::default();
    let sink = frames.clone();
    let capture = DisplayCapture::start(
        &device,
        Target::Monitor(Monitor::primary()),
        CaptureOptions {
            capture_cursor: true,
            min_update_interval_100ns: None,
        },
        move |tex, time| {
            let mut desc = Default::default();
            // SAFETY: valid texture handed to us by WGC.
            unsafe { tex.GetDesc(&mut desc) };
            if let Ok(mut f) = sink.lock() {
                f.push((desc.Width, desc.Height, time));
            }
        },
    )
    .expect("start capture");
    let (w, h) = capture.size();
    std::thread::sleep(Duration::from_millis(1500));
    drop(capture);

    let frames = frames.lock().unwrap();
    println!(
        "display {w}x{h}, {} frames in 1.5 s on {}",
        frames.len(),
        device.adapter_name()
    );
    assert!(
        !frames.is_empty(),
        "WGC always delivers at least the first frame"
    );
    for (fw, fh, _) in frames.iter() {
        assert_eq!((*fw, *fh), (w, h), "frame size must match the display");
    }
    assert!(
        frames.windows(2).all(|p| p[1].2 > p[0].2),
        "timestamps must increase"
    );
}
