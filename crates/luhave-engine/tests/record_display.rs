//! End-to-end engine tests on real hardware: capture the primary display (on Linux the screen you
//! choose when the desktop asks), encode on the GPU,
//! write MP4s, verify them with the bundled ffprobe/ffmpeg. They need an interactive desktop
//! and a hardware encoder, so they only run with `LUHAVE_CAPTURE_TESTS=1`.
#![cfg(any(windows, target_os = "linux"))]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use luhave_engine::{Engine, RecordingSpec, ReplaySpec, Target};
use luhave_media::{Backend, Resolved, probe_all};
use luhave_settings::{
    EncoderChoice, RateControl, RecordingProfile, Resolution, VideoCodec, default_profiles,
};

/// Tests share the GPU/display; run them one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

/// One failed test must not fail the others through a poisoned lock.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(target_os = "linux")]
fn main_display() -> Target {
    static SCREEN: std::sync::OnceLock<Target> = std::sync::OnceLock::new();
    SCREEN
        .get_or_init(|| luhave_capture::linux::Shared::ask(None).unwrap().target)
        .clone()
}

#[cfg(windows)]
fn main_display() -> Target {
    Target::Monitor(luhave_capture::Monitor::primary())
}

fn enabled() -> bool {
    std::env::var_os("LUHAVE_CAPTURE_TESTS").is_some()
}

fn out_dir() -> PathBuf {
    std::env::var_os("LUHAVE_TEST_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn ff_tool(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/ffmpeg/sdk/bin")
        .join(name)
        .with_extension(std::env::consts::EXE_EXTENSION)
}

struct Probe {
    codec: String,
    width: u64,
    height: u64,
    rate: String,
    frames: u64,
    duration: f64,
    bitrate: f64,
    first_is_key: bool,
}

fn probe(path: &Path) -> Probe {
    let run = |args: &[&str]| -> serde_json::Value {
        let out = Command::new(ff_tool("ffprobe"))
            .args(args)
            .arg(path)
            .output()
            .expect("run ffprobe");
        assert!(
            out.status.success(),
            "ffprobe: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let j = run(&[
        "-v",
        "error",
        "-count_frames",
        "-select_streams",
        "v:0",
        "-show_streams",
        "-show_format",
        "-of",
        "json",
    ]);
    let first = run(&[
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "packet=flags",
        "-read_intervals",
        "%+#1",
        "-of",
        "json",
    ]);
    let s = &j["streams"][0];
    let num = |v: &serde_json::Value| {
        v.as_str()
            .and_then(|x| x.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    Probe {
        codec: s["codec_name"].as_str().unwrap_or_default().into(),
        width: s["width"].as_u64().unwrap_or(0),
        height: s["height"].as_u64().unwrap_or(0),
        rate: s["r_frame_rate"].as_str().unwrap_or_default().into(),
        frames: num(&s["nb_read_frames"]) as u64,
        // The video stream's own duration (the container's also covers the audio tracks).
        duration: if s["duration"].is_string() {
            num(&s["duration"])
        } else {
            num(&j["format"]["duration"])
        },
        bitrate: num(&j["format"]["bit_rate"]),
        first_is_key: first["packets"][0]["flags"]
            .as_str()
            .is_some_and(|f| f.starts_with('K')),
    }
}

/// Decode everything; returns FFmpeg's error output (empty = clean).
fn decode_errors(path: &Path) -> String {
    let out = Command::new(ff_tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// `LUHAVE_TEST_SOFTWARE=1` runs the tests with the processor as the encoder, `LUHAVE_NO_GPU=1`
/// also captures and converts without the graphics card.
fn on_processor() -> bool {
    ["LUHAVE_TEST_SOFTWARE", "LUHAVE_NO_GPU"]
        .iter()
        .any(|v| std::env::var_os(v).is_some())
}

fn hw_profile(id: &str, rc: RateControl) -> (RecordingProfile, Backend) {
    let report = probe_all();
    let mut p = default_profiles()
        .into_iter()
        .find(|p| p.id == id)
        .expect("profile");
    p.video.encoder = if on_processor() {
        EncoderChoice::Software
    } else {
        EncoderChoice::Auto
    };
    p.video.rate_control = rc;
    let Resolved::Ok { backend, .. } = report.resolve(p.video.codec, p.video.encoder) else {
        panic!("no encoder")
    };
    assert_eq!(backend == Backend::Software, on_processor());
    (p, backend)
}

/// (codec, sample rate, channels, duration s) of every audio stream.
fn audio_streams(path: &Path) -> Vec<(String, u64, u64, f64)> {
    let out = Command::new(ff_tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=codec_name,sample_rate,channels,duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    j["streams"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| {
                    (
                        s["codec_name"].as_str().unwrap_or_default().to_owned(),
                        s["sample_rate"]
                            .as_str()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0),
                        s["channels"].as_u64().unwrap_or(0),
                        s["duration"]
                            .as_str()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0.0),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Time (s) in the file where the first sound louder than -55 dB starts.
fn sound_onset(path: &Path) -> Option<f64> {
    let out = Command::new(ff_tool("ffmpeg"))
        .args(["-v", "info", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:a:0",
            "-af",
            "silencedetect=n=-55dB:d=0.2",
            "-f",
            "null",
            "-",
        ])
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr);
    let quiet_from = log
        .lines()
        .find_map(|l| l.split("silence_start: ").nth(1))
        .and_then(|v| v.trim().parse::<f64>().ok());
    assert!(
        quiet_from.is_some_and(|t| t < 0.1),
        "cannot test: something else is playing sound on this computer"
    );
    log.lines()
        .find_map(|l| l.split("silence_end: ").nth(1))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
}

#[cfg(target_os = "linux")]
fn play_ding() {
    let wav = std::env::temp_dir().join("luhave-ding.wav");
    let made = Command::new(ff_tool("ffmpeg"))
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=880:d=1"])
        .arg(&wav)
        .status();
    assert!(made.unwrap().success());
    let mut player = Command::new("pw-play").arg(wav).spawn().unwrap();
    std::thread::spawn(move || player.wait());
}

#[cfg(windows)]
fn play_ding() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME};
    use windows::core::w;
    // SAFETY: static wide string; asynchronous playback.
    let _ = unsafe {
        PlaySoundW(
            w!("C:\\Windows\\Media\\Windows Ding.wav"),
            None,
            SND_FILENAME | SND_ASYNC,
        )
    };
}

fn cleanup(paths: &[&Path]) {
    // Recordings show the user's screen; never leave them behind.
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}

#[test]
fn manual_recording() {
    if !enabled() {
        return;
    }
    let _g = serial();
    let (profile, backend) = hw_profile(
        "recording-high-1080p60",
        RateControl::Cbr {
            bitrate_kbps: 20_000,
        },
    );
    let out = out_dir().join("luhave-test-recording.mp4");
    let engine = Engine::new();
    engine
        .start_recording(RecordingSpec {
            target: main_display(),
            output: out.clone(),
            profile,
            backend,
        })
        .unwrap();
    std::thread::sleep(Duration::from_secs(4));
    let s = engine.stop_recording().unwrap();
    println!("{s:#?}");
    let p = probe(&out);
    let errors = decode_errors(&out);
    cleanup(&[&out]);

    assert!(!s.shared_encoder);
    assert_eq!((s.convert_errors, s.dropped_pool_exhausted), (0, 0));
    assert_eq!(
        (p.codec.as_str(), p.width, p.height, p.rate.as_str()),
        ("h264", 1920, 1080, "60/1")
    );
    assert!(p.first_is_key);
    assert_eq!(p.frames, s.encoded_frames, "every frame reached the file");
    assert!(
        (p.frames as f64 - p.duration * 60.0).abs() <= 2.0,
        "CFR: {} frames / {} s",
        p.frames,
        p.duration
    );
    // Windows' encoder does not fill the bitrate up on a still screen.
    let range = if on_processor() {
        0.0..25e6
    } else {
        15e6..25e6
    };
    assert!(range.contains(&p.bitrate), "bitrate {}", p.bitrate);
    assert_eq!(errors, "", "decodes cleanly");
}

#[test]
fn instant_replay_saves_and_shared_recording() {
    if !enabled() {
        return;
    }
    let _g = serial();
    // Replay profile: 1 s keyframes.
    let (replay_profile, backend) = hw_profile(
        "replay-balanced-1080p60",
        RateControl::Cbr {
            bitrate_kbps: 15_000,
        },
    );
    let engine = Engine::new();
    engine
        .start_replay(ReplaySpec {
            target: main_display(),
            profile: replay_profile.clone(),
            backend,
            duration_secs: 10,
            max_memory_bytes: 512 << 20,
        })
        .unwrap();
    std::thread::sleep(Duration::from_secs(4));
    let st = engine.replay_status();
    println!("replay status after 4 s: {st:?}");
    assert!(
        st.active && st.buffered_secs > 3.0 && st.buffered_secs <= 10.5,
        "{st:?}"
    );

    // Two concurrent saves of different lengths.
    let a = out_dir().join("luhave-test-replay-2s.mp4");
    let b = out_dir().join("luhave-test-replay-all.mp4");
    let ha = engine.save_replay(2.0, a.clone()).unwrap();
    let hb = engine.save_replay(30.0, b.clone()).unwrap();
    let (sa, sb) = (ha.join().unwrap().unwrap(), hb.join().unwrap().unwrap());
    println!("saved {sa:?}\nsaved {sb:?}");
    // Capture kept going while saving.
    std::thread::sleep(Duration::from_millis(500));
    assert!(engine.replay_status().buffered_secs > st.buffered_secs);

    // A recording with the identical profile shares the replay encoder.
    let rec = out_dir().join("luhave-test-shared-recording.mp4");
    engine
        .start_recording(RecordingSpec {
            target: main_display(),
            output: rec.clone(),
            profile: replay_profile.clone(),
            backend,
        })
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let rs = engine.stop_recording().unwrap();
    println!("shared recording: {rs:#?}");
    assert!(
        engine.replay_status().active,
        "replay keeps running after the recording stops"
    );

    // A recording with a different profile gets its own lane on the same capture.
    let (mut other, b2) = hw_profile(
        "recording-high-1080p60",
        RateControl::Cbr {
            bitrate_kbps: 10_000,
        },
    );
    other.video.resolution = Resolution::Fixed {
        width: 1280,
        height: 720,
    };
    let rec2 = out_dir().join("luhave-test-separate-recording.mp4");
    engine
        .start_recording(RecordingSpec {
            target: main_display(),
            output: rec2.clone(),
            profile: other,
            backend: b2,
        })
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let rs2 = engine.stop_recording().unwrap();
    engine.stop_replay().unwrap();

    let (pa, pb, pr, pr2) = (probe(&a), probe(&b), probe(&rec), probe(&rec2));
    let errs = [
        decode_errors(&a),
        decode_errors(&b),
        decode_errors(&rec),
        decode_errors(&rec2),
    ];
    let audio = [
        audio_streams(&a),
        audio_streams(&b),
        audio_streams(&rec),
        audio_streams(&rec2),
    ];
    cleanup(&[&a, &b, &rec, &rec2]);
    println!("audio streams: {audio:?}");
    for (i, streams) in audio.iter().enumerate() {
        assert_eq!(streams.len(), 1, "file {i}: one audio track (system audio)");
        assert_eq!(
            (streams[0].0.as_str(), streams[0].1, streams[0].2),
            ("aac", 48_000, 2),
            "file {i}"
        );
    }
    // Saved replay audio covers the clip (it may end up to the mixer latency earlier).
    assert!(
        (audio[0][0].3 - pa.duration).abs() < 0.35,
        "2 s save audio {} s vs video {} s",
        audio[0][0].3,
        pa.duration
    );
    println!(
        "2s save: {} frames {:.2}s | full save: {} frames {:.2}s | shared rec: {} frames | 720p rec: {}x{} {} frames",
        pa.frames,
        pa.duration,
        pb.frames,
        pb.duration,
        pr.frames,
        pr2.width,
        pr2.height,
        pr2.frames
    );

    for (name, p) in [
        ("2s", &pa),
        ("all", &pb),
        ("shared", &pr),
        ("separate", &pr2),
    ] {
        assert!(p.first_is_key, "{name}: must start with a keyframe");
    }
    assert_eq!(
        errs,
        [String::new(), String::new(), String::new(), String::new()],
        "all files decode cleanly"
    );
    // 2 s request with 1 s keyframes: between 2 and 3 s.
    assert!(
        pa.duration >= 1.95 && pa.duration <= 3.05,
        "2 s save is {} s",
        pa.duration
    );
    assert!((sa.duration_secs - pa.duration).abs() < 0.05);
    // "30 s" request returns everything buffered (≈ 4 s here).
    assert!(
        pb.duration > 3.0 && pb.duration <= 10.5,
        "full save is {} s",
        pb.duration
    );
    assert!(
        rs.shared_encoder,
        "identical profile must share the replay encoder"
    );
    assert!(
        pr.duration >= 2.0 && pr.duration <= 3.2,
        "shared recording starts at the previous keyframe: {} s",
        pr.duration
    );
    assert!(!rs2.shared_encoder);
    assert_eq!((pr2.width, pr2.height), (1280, 720));
}

/// A sound played at a known moment must appear at that moment in the file (audio is
/// placed on the same clock as video). Plays the Windows "Ding" sound.
#[test]
fn audio_is_in_sync_with_video() {
    check_sync(false);
}

/// The sound of one program (this test) alone.
// Not available on Linux yet.
#[cfg(windows)]
#[test]
fn game_audio_is_in_sync_with_video() {
    check_sync(true);
}

fn check_sync(game: bool) {
    if !enabled() {
        return;
    }
    let _g = serial();
    let (profile, backend) = hw_profile(
        "recording-high-1080p60",
        RateControl::Cbr {
            bitrate_kbps: 10_000,
        },
    );
    let out = out_dir().join("luhave-test-av-sync.mp4");
    let engine = Engine::new();
    engine.set_audio_settings(luhave_engine::AudioSettings {
        system: (!game).then_some(luhave_engine::DeviceSettings {
            volume: 1.0,
            device: None,
        }),
        game: game.then_some(1.0),
        microphone: None,
        separate_tracks: true,
    });
    engine.set_game(Some(std::process::id()));
    let t0 = std::time::Instant::now();
    engine
        .start_recording(RecordingSpec {
            target: main_display(),
            output: out.clone(),
            profile,
            backend,
        })
        .unwrap();
    let started = t0.elapsed().as_secs_f64();
    std::thread::sleep(Duration::from_millis(1500));
    let played_at = t0.elapsed().as_secs_f64();
    play_ding();
    std::thread::sleep(Duration::from_millis(2500));
    let s = engine.stop_recording().unwrap();

    let p = probe(&out);
    let audio = audio_streams(&out);
    let onset = sound_onset(&out);
    let errors = decode_errors(&out);
    cleanup(&[&out]);

    println!(
        "start_recording took {started:.3}s; ding played at {played_at:.3}s; onset in file {onset:?}; audio {audio:?}; video {:.3}s",
        p.duration
    );
    assert_eq!(errors, "");
    assert_eq!(s.audio_tracks, 1);
    assert_eq!(audio.len(), 1);
    // Audio covers the recording (ends at most the mixer latency + one frame early).
    assert!(
        (audio[0].3 - p.duration).abs() < 0.35,
        "audio {} s vs video {} s",
        audio[0].3,
        p.duration
    );
    // The file's time 0 is the first video frame, ≈ when start_recording returned (the
    // lane starts encoding within a frame or two). Playback latency of the device adds a
    // little, so the sound may appear slightly *after* the wall-clock moment, never before.
    let onset = onset.expect("the ding must be audible in the recording (is the output muted?)");
    let expected = played_at - started;
    let error = onset - expected;
    println!(
        "A/V placement: sound at {onset:.3}s, expected ≈ {expected:.3}s, offset {:+.0} ms",
        error * 1000.0
    );
    assert!(
        (-0.08..=0.25).contains(&error),
        "audio is misplaced by {:+.0} ms",
        error * 1000.0
    );
}

/// (codec profile, level, B-frame reorder depth, frame types in presentation order).
fn video_details(path: &Path) -> (String, i64, i64, String) {
    let out = Command::new(ff_tool("ffprobe"))
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .arg("stream=profile,level,has_b_frames:frame=pict_type,key_frame")
        .args(["-of", "json"])
        .arg(path)
        .output()
        .unwrap();
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let s = &j["streams"][0];
    let types = j["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(
            |f| match (f["key_frame"].as_i64(), f["pict_type"].as_str()) {
                (Some(1), _) => "K",
                (_, Some(t)) => t,
                _ => "?",
            },
        )
        .collect();
    (
        s["profile"].as_str().unwrap_or_default().to_owned(),
        s["level"].as_i64().unwrap_or(0),
        s["has_b_frames"].as_i64().unwrap_or(0),
        types,
    )
}

fn record(profile: RecordingProfile, backend: Backend, name: &str, secs: u64) -> PathBuf {
    let out = out_dir().join(name);
    let engine = Engine::new();
    engine
        .start_recording(RecordingSpec {
            target: main_display(),
            output: out.clone(),
            profile,
            backend,
        })
        .unwrap();
    std::thread::sleep(Duration::from_secs(secs));
    let s = engine.stop_recording().unwrap();
    println!("{name}: {s:?}");
    assert_eq!(s.dropped_pool_exhausted, 0, "enough GPU surfaces");
    out
}

/// What a profile says is what the file contains.
#[test]
fn profile_settings_reach_the_file() {
    if !enabled() || on_processor() {
        return;
    }
    let _g = serial();

    // HEVC, odd size and frame rate, long lookahead, explicit B-frames, 0.5 s keyframes.
    let (mut p, _) = hw_profile(
        "recording-high-1080p60",
        RateControl::Cbr {
            bitrate_kbps: 12_000,
        },
    );
    p.video.codec = VideoCodec::Hevc;
    let Resolved::Ok { backend, .. } = probe_all().resolve(VideoCodec::Hevc, EncoderChoice::Auto)
    else {
        println!("skipped: no HEVC encoder");
        return;
    };
    p.video.resolution = Resolution::Fixed {
        width: 1600,
        height: 900,
    };
    p.video.fps = 48;
    p.video.keyframe_interval_ms = 500;
    p.video.advanced.preset = Some("p5".into());
    p.video.advanced.b_frames = Some(3);
    p.video.advanced.lookahead_frames = Some(32);
    p.video.advanced.spatial_aq = Some(true);
    p.video.advanced.level = Some("5.1".into());
    let f = record(p, backend, "luhave-test-settings-hevc.mp4", 4);
    let (a, (profile, level, reorder, types), errors) =
        (probe(&f), video_details(&f), decode_errors(&f));
    cleanup(&[&f]);
    println!("{profile} {level} {reorder} {types}");
    assert_eq!(
        (a.codec.as_str(), a.width, a.height, a.rate.as_str()),
        ("hevc", 1600, 900, "48/1")
    );
    assert_eq!((profile.as_str(), level), ("Main", 153));
    // With lookahead NVENC uses fewer B-frames than allowed where the picture moves.
    assert!(reorder > 0 && types.contains('B') && !types.contains("BBBB"));
    // With lookahead NVENC adds keyframes at scene cuts, so this depends on what is on screen.
    let gaps: Vec<usize> = types.split('K').skip(1).map(|g| g.len() + 1).collect();
    assert!(types.starts_with('K') && gaps.contains(&24), "{types}");
    assert!(gaps.iter().all(|g| *g <= 24), "at most 24 frames: {types}");
    // A still desktop may need less; accuracy is tested with noise in luhave-media.
    assert!(a.bitrate < 12e6 * 1.2, "bitrate {}", a.bitrate);
    assert_eq!(errors, "");

    // H.264 Main without B-frames; a higher QP must give a much smaller file.
    let mut sizes = Vec::new();
    for qp in [18, 40] {
        let (mut p, backend) = hw_profile("recording-high-1080p60", RateControl::Cqp { qp });
        p.video.resolution = Resolution::Native;
        p.video.fps = 30;
        p.video.advanced.b_frames = Some(0);
        p.video.advanced.profile = Some("main".into());
        let f = record(p, backend, "luhave-test-settings-cqp.mp4", 3);
        let (a, (profile, _, reorder, types)) = (probe(&f), video_details(&f));
        cleanup(&[&f]);
        let display = main_display().capture_size().unwrap();
        assert_eq!(
            (a.width as u32, a.height as u32),
            (display.0 & !1, display.1 & !1)
        );
        assert_eq!(
            (a.rate.as_str(), profile.as_str(), reorder),
            ("30/1", "Main", 0)
        );
        assert!(!types.contains('B'), "{types}");
        println!("QP {qp}: {} kbps", a.bitrate / 1000.0);
        sizes.push(a.bitrate);
    }
    assert!(sizes[0] > sizes[1] * 1.5, "QP has an effect: {sizes:?}");

    // This preset looks ahead on its own; `record` checks that no picture was dropped for it.
    let (mut p, backend) = hw_profile("recording-high-1080p60", RateControl::Cqp { qp: 30 });
    if backend == luhave_media::Backend::Nvenc {
        p.video.advanced.preset = Some("p7".into());
        let f = record(p, backend, "luhave-test-settings-p7.mp4", 4);
        let errors = decode_errors(&f);
        cleanup(&[&f]);
        assert_eq!(errors, "");
    }
}

/// The same for encoding on the processor, with the settings it has.
// There is no such encoder for Linux.
#[cfg(windows)]
#[test]
fn processor_settings_reach_the_file() {
    if !enabled() {
        return;
    }
    let _g = serial();
    let mut rates = Vec::new();
    for quality in [15, 45] {
        let mut p = default_profiles().remove(0);
        p.video.rate_control = RateControl::Cq {
            quality,
            max_kbps: None,
        };
        p.video.resolution = Resolution::Fixed {
            width: 1280,
            height: 1024,
        };
        p.video.fps = 30;
        p.video.keyframe_interval_ms = 500;
        let f = record(p, Backend::Software, "luhave-test-processor.mp4", 3);
        let (a, (profile, _, reorder, types)) = (probe(&f), video_details(&f));
        let errors = decode_errors(&f);
        cleanup(&[&f]);
        assert_eq!(
            (a.codec.as_str(), a.width, a.height, a.rate.as_str()),
            ("h264", 1280, 1024, "30/1")
        );
        assert_eq!((profile.as_str(), reorder), ("High", 0));
        let gaps: Vec<usize> = types.split('K').skip(1).map(|g| g.len() + 1).collect();
        assert!(gaps.len() > 3 && gaps[..gaps.len() - 1].iter().all(|g| *g == 15));
        assert_eq!(errors, "");
        rates.push(a.bitrate);
    }
    println!("CQ 15 and 45: {rates:?}");
    assert!(
        rates[0] > rates[1] * 1.5,
        "quality has an effect: {rates:?}"
    );
}

/// A recording with its own encoder starts right away next to a running replay, even if
/// nothing moves on the screen (Windows only sends pictures when something changes).
#[test]
fn second_encoder_starts_on_a_still_screen() {
    if !enabled() {
        return;
    }
    let _g = serial();
    let cbr = |bitrate_kbps| RateControl::Cbr { bitrate_kbps };
    let (replay, backend) = hw_profile("replay-balanced-1080p60", cbr(15_000));
    let engine = Engine::new();
    engine
        .start_replay(ReplaySpec {
            target: main_display(),
            profile: replay,
            backend,
            duration_secs: 10,
            max_memory_bytes: 512 << 20,
        })
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let (profile, backend) = hw_profile("recording-high-1080p60", cbr(20_000));
    let out = out_dir().join("luhave-test-second-encoder.mp4");
    engine
        .start_recording(RecordingSpec {
            target: main_display(),
            output: out.clone(),
            profile,
            backend,
        })
        .unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let s = engine.stop_recording().unwrap();
    let replay = engine.replay_status();
    engine.stop_replay().unwrap();
    let p = probe(&out);
    cleanup(&[&out]);
    println!(
        "{s:?}
{replay:?}"
    );
    assert!(!s.shared_encoder);
    assert!(p.frames > 140, "{} frames in 3 s", p.frames);
    assert!(replay.buffered_secs > 4.0, "{replay:?}");
}
