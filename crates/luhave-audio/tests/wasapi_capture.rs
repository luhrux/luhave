//! Real WASAPI capture. Needs audio hardware and plays a short system sound, so it only runs
//! with `LUHAVE_CAPTURE_TESTS=1`.
#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use luhave_audio::timeline::{SampleTimeline, sample_index};
use luhave_audio::{AudioSource, Input, SourceStatus, devices};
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
        Input::System { device: None },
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
        Input::Microphone { device: None },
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

/// Loudest sample of the last 3 s.
fn peak(timeline: &Mutex<SampleTimeline>, clock: Clock) -> f32 {
    let n = 48_000 * 3;
    let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
    let end = sample_index(clock.now_micros());
    timeline
        .lock()
        .unwrap()
        .take(end - n as i64, &mut l, &mut r);
    l.iter().chain(&r).fold(0.0f32, |m, v| m.max(v.abs()))
}

fn ding(seconds_before: u32) -> std::process::Child {
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command"])
        .arg(format!(
            "Start-Sleep {seconds_before}; (New-Object Media.SoundPlayer 'C:\\Windows\\Media\\Windows Ding.wav').PlaySync()"
        ))
        .spawn()
        .unwrap()
}

/// Only the chosen program is heard, and nothing while none is chosen.
#[test]
fn one_program_is_captured_alone() {
    use std::sync::atomic::{AtomicU32, Ordering};
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() {
        return;
    }
    let clock = Clock::new();
    let timeline = Arc::new(Mutex::new(SampleTimeline::new(10.0)));
    let status = Arc::new(Mutex::new(SourceStatus::Starting));
    let pid = Arc::new(AtomicU32::new(0));
    let src = AudioSource::start(
        Input::Game { pid: pid.clone() },
        clock,
        timeline.clone(),
        status.clone(),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(*status.lock().unwrap(), SourceStatus::Waiting);

    // A program is chosen while the sound plays elsewhere.
    let mut other = std::process::Command::new("cmd")
        .args(["/c", "ping -n 3 127.0.0.1 >nul"])
        .spawn()
        .unwrap();
    pid.store(other.id(), Ordering::SeqCst);
    assert!(ding(0).wait().unwrap().success());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(*status.lock().unwrap(), SourceStatus::Running);
    let quiet = peak(&timeline, clock);
    let _ = other.wait();

    let mut player = ding(2);
    pid.store(player.id(), Ordering::SeqCst);
    assert!(player.wait().unwrap().success());
    std::thread::sleep(Duration::from_millis(200));
    let loud = peak(&timeline, clock);
    drop(src);
    println!("other program: {quiet:.4}, chosen program: {loud:.4}");
    assert!(quiet < 0.0001, "heard a program that was not chosen");
    assert!(loud > 0.01, "the chosen program was not heard");
}

#[test]
fn devices_can_be_listed_and_chosen() {
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() {
        return;
    }
    let (outputs, inputs) = devices().unwrap();
    println!("{} outputs, {} inputs", outputs.len(), inputs.len());
    for list in [&outputs, &inputs] {
        assert!(list.iter().all(|d| !d.id.is_empty() && !d.name.is_empty()));
        assert!(list.is_empty() || list.iter().filter(|d| d.default).count() == 1);
    }
    for d in &outputs {
        let status = Arc::new(Mutex::new(SourceStatus::Starting));
        let timeline = Arc::new(Mutex::new(SampleTimeline::new(2.0)));
        let device = Some(d.id.clone());
        let src = AudioSource::start(
            Input::System { device },
            Clock::new(),
            timeline,
            status.clone(),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(600));
        let s = status.lock().unwrap().clone();
        drop(src);
        assert_eq!(s, SourceStatus::Running, "{}", d.name);
    }
    let status = Arc::new(Mutex::new(SourceStatus::Starting));
    let src = AudioSource::start(
        Input::Microphone {
            device: Some("{0.0.1.00000000}.{00000000-0000-0000-0000-000000000000}".into()),
        },
        Clock::new(),
        Arc::new(Mutex::new(SampleTimeline::new(2.0))),
        status.clone(),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let s = status.lock().unwrap().clone();
    drop(src);
    println!("{s:?}");
    assert!(matches!(s, SourceStatus::Error(m) if m.contains("not connected")));
}
