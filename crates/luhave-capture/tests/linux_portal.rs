//! The desktop's screen sharing on Linux. Opt-in, inside a desktop that shares its screen without
//! asking: `LUHAVE_CAPTURE_TESTS=1 cargo test`. With `LUHAVE_EXPECT_COLOR=204060` the middle of the
//! screen must have that colour.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use luhave_capture::linux::{Device, PixelOrder, Shared};
use luhave_capture::{CaptureOptions, DisplayCapture};

#[test]
fn shares_the_screen() {
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() {
        return;
    }
    let shared = Shared::ask(None).unwrap();
    let target = shared.target;
    let size = target.capture_size().unwrap();
    println!("{target:?}, can be restored: {}", shared.token.is_some());

    for _ in 0..3 {
        let (picture_size, color) = target
            .picture(|p| {
                let (w, h) = p.size;
                let at = h as usize / 2 * p.stride + w as usize / 2 * 4;
                let px = &p.data[at..at + 3];
                let rgb = match p.order {
                    PixelOrder::Rgbx => [px[0], px[1], px[2]],
                    PixelOrder::Bgrx => [px[2], px[1], px[0]],
                };
                (p.size, rgb.map(|c| format!("{c:02x}")).concat())
            })
            .unwrap();
        assert_eq!(picture_size, size);
        println!("middle: {color}");
        if let Ok(expected) = std::env::var("LUHAVE_EXPECT_COLOR") {
            assert_eq!(color, expected);
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    // Every receiver gets at least the current picture, also on a still screen, and a limited one
    // not more than it asked for.
    let count = |fps: Option<i64>| {
        let n = Arc::new(AtomicUsize::new(0));
        let c = n.clone();
        let options = CaptureOptions {
            capture_cursor: true,
            min_update_interval_100ns: fps.map(|f| 10_000_000 / f),
        };
        let capture = DisplayCapture::start(&Device, target.clone(), options, move |_, _| {
            c.fetch_add(1, Ordering::Relaxed);
        });
        (n, capture.unwrap())
    };
    let (all, _a) = count(None);
    let (some, _b) = count(Some(20));
    std::thread::sleep(Duration::from_secs(3));
    let (all, some) = (all.load(Ordering::Relaxed), some.load(Ordering::Relaxed));
    println!("pictures in 3 s: {all}, limited to 20 per second: {some}");
    assert!(all >= 1 && (1..=62).contains(&some));
    if all > 100 {
        assert!(some >= 55, "{some}");
    }
    assert!(target.exists());
    drop((_a, _b, target));

    if let Some(token) = shared.token {
        let again = Shared::ask(Some(&token)).unwrap();
        assert_eq!(again.target.capture_size().unwrap(), size);
        assert!(again.token.is_some());
    }
}
