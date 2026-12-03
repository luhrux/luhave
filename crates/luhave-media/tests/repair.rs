//! Repairing a fragmented MP4 that was cut off mid-write (simulated crash).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use luhave_media::remux::{inspect, remux_to_mp4, trim_to_mp4};

#[test]
fn trims_losslessly_from_the_previous_keyframe() {
    let dir = tempfile::tempdir().unwrap();
    let full = dir.path().join("full.mp4");
    make_fragmented(&full); // 6 s, keyframe every 1 s
    let out = dir.path().join("trim.mp4");
    let st = trim_to_mp4(&full, &out, 2_400_000, 4_000_000).unwrap();
    assert_eq!(
        st.start_us, 2_000_000,
        "starts at the keyframe before 2.4 s: {st:?}"
    );
    assert_eq!(decode_errors(&out), "");
    let info = inspect(&out).unwrap();
    assert!((1_900..=2_100).contains(&info.duration_ms), "{info:?}");
}

#[test]
fn makes_a_jpeg_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let full = dir.path().join("full.mp4");
    make_fragmented(&full);
    let jpg = dir.path().join("t.jpg");
    luhave_media::thumb::thumbnail(&full, &jpg, 1.0, 320).unwrap();
    let bytes = std::fs::read(&jpg).unwrap();
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "JPEG signature");
    assert!(bytes.len() > 1000);
}

fn ffmpeg() -> PathBuf {
    let exe = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/ffmpeg/sdk/bin")
        .join(exe)
}

/// 6 s, 30 fps test pattern, H.264 (Windows encoder) or AV1, fragmented every keyframe (1 s).
fn make_fragmented(path: &Path) {
    let st = Command::new(ffmpeg())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=30",
            "-t",
            "6",
        ])
        .args(if cfg!(windows) {
            ["-c:v", "h264_mf", "-b:v", "2M", "-g", "30"]
        } else {
            ["-c:v", "libsvtav1", "-preset", "12", "-g", "30"]
        })
        .args(["-movflags", "frag_keyframe+empty_moov+default_base_moof"])
        .arg(path)
        .status()
        .expect("run ffmpeg");
    assert!(st.success());
}

/// Decode the whole file; returns FFmpeg's error output (empty = clean).
fn decode_errors(path: &Path) -> String {
    let out = Command::new(ffmpeg())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn repairs_truncated_recording() {
    let dir = tempfile::tempdir().unwrap();
    let full = dir.path().join("full.mp4");
    make_fragmented(&full);

    // Simulate a crash: keep the first 70 % of the bytes.
    let bytes = std::fs::read(&full).unwrap();
    let cut = dir.path().join("crashed.mp4");
    std::fs::write(&cut, &bytes[..bytes.len() * 7 / 10]).unwrap();
    assert!(
        !decode_errors(&cut).is_empty(),
        "the cut file should be damaged"
    );

    let fixed = dir.path().join("fixed.mp4");
    let stats = remux_to_mp4(&cut, &fixed).unwrap();
    assert!(stats.truncated, "{stats:?}");
    assert!(stats.packets > 60, "most of the video survives: {stats:?}");
    assert_eq!(decode_errors(&fixed), "", "repaired file decodes cleanly");

    let info = inspect(&fixed).unwrap();
    assert_eq!(
        info.video_codec.as_deref(),
        Some(if cfg!(windows) { "h264" } else { "av1" })
    );
    assert_eq!((info.width, info.height), (Some(640), Some(360)));
    assert!(
        info.duration_ms > 2_000 && info.duration_ms < 6_000,
        "{info:?}"
    );
}

#[test]
fn intact_file_is_copied_completely() {
    let dir = tempfile::tempdir().unwrap();
    let full = dir.path().join("full.mp4");
    make_fragmented(&full);
    let out = dir.path().join("copy.mp4");
    let stats = remux_to_mp4(&full, &out).unwrap();
    assert!(!stats.truncated);
    assert_eq!(stats.packets, 180, "6 s × 30 fps");
    let info = inspect(&out).unwrap();
    assert!((info.duration_ms - 6_000).abs() <= 40, "{info:?}");
    assert_eq!(info.fps, Some(30.0));
}

/// MD5 of every decoded video frame, in display order.
fn frame_hashes(path: &Path) -> Vec<String> {
    let out = Command::new(ffmpeg())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-fps_mode",
            "passthrough",
            "-f",
            "framemd5",
            "-",
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.rsplit(',').next())
        .map(|h| h.trim().to_owned())
        .collect()
}

/// With B-frames, packets are stored out of display order. Wherever the cut ends, no frame
/// the remaining ones depend on may be missing: the result must be bit-identical to the source.
#[test]
fn trimming_with_b_frames_is_bit_exact() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("b.mp4");
    let st = Command::new(ffmpeg())
        .args(["-v", "error", "-y", "-f", "lavfi"])
        .args(["-i", "testsrc2=size=320x180:rate=30", "-t", "4"])
        .args(["-c:v", "mpeg4", "-bf", "2", "-g", "30", "-q:v", "3"])
        .arg(&src)
        .status()
        .unwrap();
    assert!(st.success());
    let source = frame_hashes(&src);
    assert_eq!(source.len(), 120);
    // Every possible end position relative to the B-frame pattern.
    for end_frame in 70..76i64 {
        let out = dir.path().join(format!("t{end_frame}.mp4"));
        let end_us = end_frame * 1_000_000 / 30 + 1000;
        let stats = trim_to_mp4(&src, &out, 1_200_000, end_us).unwrap();
        let first = (stats.start_us as f64 * 30.0 / 1e6).round() as usize;
        let got = frame_hashes(&out);
        assert!(
            got.len() as i64 >= end_frame - first as i64,
            "end {end_frame}: only {} frames from {first}",
            got.len()
        );
        assert_eq!(
            got,
            source[first..first + got.len()],
            "frames differ from the source (end frame {end_frame}, start {first})"
        );
    }
}
