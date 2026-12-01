//! End-to-end engine tests on real hardware: capture the primary display, encode on the GPU,
//! write MP4s, verify them with the bundled ffprobe/ffmpeg. They need an interactive desktop
//! and a hardware encoder, so they only run with `LUHAVE_CAPTURE_TESTS=1`.
#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use luhave_engine::{Engine, RecordingSpec, ReplaySpec};
use luhave_media::{Backend, Resolved, probe_all};
use luhave_settings::{EncoderChoice, RateControl, RecordingProfile, Resolution, default_profiles};

/// Tests share the GPU/display; run them one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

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
        let out = Command::new(ff_tool("ffprobe.exe"))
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
        duration: num(&j["format"]["duration"]),
        bitrate: num(&j["format"]["bit_rate"]),
        first_is_key: first["packets"][0]["flags"]
            .as_str()
            .is_some_and(|f| f.starts_with('K')),
    }
}

/// Decode everything; returns FFmpeg's error output (empty = clean).
fn decode_errors(path: &Path) -> String {
    let out = Command::new(ff_tool("ffmpeg.exe"))
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn hw_profile(id: &str, rc: RateControl) -> (RecordingProfile, Backend) {
    let report = probe_all();
    let mut p = default_profiles()
        .into_iter()
        .find(|p| p.id == id)
        .expect("profile");
    p.video.encoder = EncoderChoice::Auto;
    p.video.rate_control = rc;
    let Resolved::Ok { backend, .. } = report.resolve(p.video.codec, p.video.encoder) else {
        panic!("no encoder")
    };
    assert_ne!(backend, Backend::Software, "needs a hardware encoder");
    (p, backend)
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
    let _g = SERIAL.lock().unwrap();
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
    assert!(
        (p.bitrate / 20e6 - 1.0).abs() < 0.25,
        "bitrate {}",
        p.bitrate
    );
    assert_eq!(errors, "", "decodes cleanly");
}

#[test]
fn instant_replay_saves_and_shared_recording() {
    if !enabled() {
        return;
    }
    let _g = SERIAL.lock().unwrap();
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
    cleanup(&[&a, &b, &rec, &rec2]);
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
