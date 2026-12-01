//! Real WASAPI capture. Needs audio hardware and plays a short system sound, so it only runs
//! with `LUHAVE_CAPTURE_TESTS=1`.
#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use luhave_audio::timeline::{SampleTimeline, sample_index};
use luhave_audio::{AudioSource, SourceKind, SourceStatus};
use luhave_core::clock::Clock;

#[test]
fn loopback_captures_played_sound() {
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() {
        return;
    }
    let clock = Clock::new();
    let timeline = Arc::new(Mutex::new(SampleTimeline::new(10.0)));
    let status = Arc::new(Mutex::new(SourceStatus::Starting));
    let src = AudioSource::start(
        SourceKind::SystemLoopback,
        clock,
        timeline.clone(),
        status.clone(),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(*status.lock().unwrap(), SourceStatus::Running);

    // Play a sound through the default output device (via .NET, no extra deps).
    let played = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "(New-Object Media.SoundPlayer 'C:\\Windows\\Media\\Windows Ding.wav').PlaySync()",
        ])
        .status()
        .unwrap();
    assert!(played.success());
    std::thread::sleep(Duration::from_millis(300));
    let end = sample_index(clock.now_micros());
    drop(src);

    let n = 48_000 * 3;
    let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
    timeline
        .lock()
        .unwrap()
        .take(end - n as i64, &mut l, &mut r);
    let peak = l.iter().chain(&r).fold(0.0f32, |m, v| m.max(v.abs()));
    println!("loopback peak amplitude over last 3 s: {peak:.3}");
    assert!(peak > 0.01, "no sound captured (is the output muted?)");
}

#[test]
fn microphone_source_reports_a_status() {
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() {
        return;
    }
    let status = Arc::new(Mutex::new(SourceStatus::Starting));
    let src = AudioSource::start(
        SourceKind::Microphone,
        Clock::new(),
        Arc::new(Mutex::new(SampleTimeline::new(2.0))),
        status.clone(),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let s = status.lock().unwrap().clone();
    println!("microphone status: {s:?}");
    assert!(
        matches!(s, SourceStatus::Running | SourceStatus::Error(_)),
        "{s:?}"
    );
    drop(src);
}
