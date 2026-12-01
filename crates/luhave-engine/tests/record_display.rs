//! End-to-end: capture the primary display → GPU NV12 → hardware encoder → MP4, then
//! verify the file with the bundled ffprobe/ffmpeg. Needs an interactive desktop and a
//! hardware encoder, so it only runs with `LUHAVE_CAPTURE_TESTS=1`.
#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use luhave_capture::Monitor;
use luhave_engine::{Recorder, RecordingSpec};
use luhave_media::{Backend, Resolved, probe_all};
use luhave_settings::{EncoderChoice, RateControl, default_profiles};

fn enabled() -> bool {
    std::env::var_os("LUHAVE_CAPTURE_TESTS").is_some()
}

fn ff_tool(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/ffmpeg/sdk/bin")
        .join(name)
}

fn probe_json(path: &Path) -> serde_json::Value {
    let out = Command::new(ff_tool("ffprobe.exe"))
        .args([
            "-v",
            "error",
            "-count_frames",
            "-select_streams",
            "v:0",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .expect("run ffprobe");
    assert!(
        out.status.success(),
        "ffprobe failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("ffprobe json")
}

#[test]
fn records_display_to_mp4_with_hardware_encoder() {
    if !enabled() {
        return;
    }
    let report = probe_all();
    let mut profile = default_profiles()
        .into_iter()
        .find(|p| p.id == "recording-high-1080p60")
        .expect("profile");
    profile.video.encoder = EncoderChoice::Auto;
    let Resolved::Ok {
        backend,
        ffmpeg_name,
        ..
    } = report.resolve(profile.video.codec, profile.video.encoder)
    else {
        panic!("no encoder available");
    };
    assert_ne!(
        backend,
        Backend::Software,
        "this test needs a hardware encoder"
    );
    // Fixed, easily checked bitrate.
    profile.video.rate_control = RateControl::Cbr {
        bitrate_kbps: 20_000,
    };

    let dir = std::env::var_os("LUHAVE_TEST_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let output = dir.join("luhave-record-test.mp4");
    let _ = std::fs::remove_file(&output);

    let rec = Recorder::start(RecordingSpec {
        output: output.clone(),
        profile,
        backend,
        monitor: Monitor::primary(),
        capture_cursor: true,
    })
    .expect("start recording");
    std::thread::sleep(Duration::from_secs(4));
    let summary = rec.stop().expect("stop recording");
    println!("{summary:#?}");

    assert_eq!(summary.encoder, ffmpeg_name);
    assert_eq!(summary.convert_errors, 0);
    assert_eq!(
        summary.dropped_pool_exhausted, 0,
        "encoder surfaces ran out"
    );

    let j = probe_json(&output);
    let s = &j["streams"][0];
    println!(
        "ffprobe: codec={} {}x{} r={} frames={} duration={} bitrate={}",
        s["codec_name"],
        s["width"],
        s["height"],
        s["r_frame_rate"],
        s["nb_read_frames"],
        j["format"]["duration"],
        j["format"]["bit_rate"]
    );
    assert_eq!(s["codec_name"], "h264");
    assert_eq!(s["width"], 1920);
    assert_eq!(s["height"], 1080);
    assert_eq!(s["r_frame_rate"], "60/1");
    assert_eq!(s["color_space"], "bt709");
    assert_eq!(s["color_range"], "tv");
    let frames: u64 = s["nb_read_frames"]
        .as_str()
        .and_then(|v| v.parse().ok())
        .expect("frame count");
    assert_eq!(
        frames, summary.encoded_frames,
        "every encoded frame is in the file"
    );
    let duration: f64 = j["format"]["duration"]
        .as_str()
        .and_then(|v| v.parse().ok())
        .expect("duration");
    assert!(
        (duration - summary.duration_secs).abs() < 0.25,
        "file {duration}s vs wall {}s",
        summary.duration_secs
    );
    // Constant 60 fps: frames ≈ duration × 60.
    assert!(
        (frames as f64 - duration * 60.0).abs() <= 2.0,
        "{frames} frames for {duration}s"
    );
    // CBR 20 Mbps: average within ±25 % (short clips start with a large keyframe).
    let bitrate: f64 = j["format"]["bit_rate"]
        .as_str()
        .and_then(|v| v.parse().ok())
        .expect("bitrate");
    assert!((bitrate / 20e6 - 1.0).abs() < 0.25, "bitrate {bitrate}");

    // Decode one frame and make sure it is a real picture (not black/green/garbage).
    let png = dir.join("luhave-record-test.png");
    let ok = Command::new(ff_tool("ffmpeg.exe"))
        .args(["-v", "error", "-y", "-ss", "2", "-i"])
        .arg(&output)
        .args(["-frames:v", "1", "-vf", "signalstats,metadata=print:file=-"])
        .arg(&png)
        .output()
        .expect("run ffmpeg");
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let stats = String::from_utf8_lossy(&ok.stdout);
    let yavg: f64 = stats
        .lines()
        .find_map(|l| l.strip_prefix("lavfi.signalstats.YAVG="))
        .and_then(|v| v.trim().parse().ok())
        .expect("YAVG");
    println!(
        "decoded frame luma average {yavg:.1}; frame saved to {}",
        png.display()
    );
    assert!(yavg > 17.0, "frame is black (YAVG {yavg})");
}
