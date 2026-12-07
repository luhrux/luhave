//! The 720p copy made for share links, from real encoded test clips.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use luhave_media::Resolved;
use luhave_media::remux::inspect;
use luhave_media::share::{ShareSpec, make_copy, plan};
use luhave_settings::{EncoderChoice, VideoCodec};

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

/// The H.264 encoder Luhave would pick on this computer, or `None` (Linux without a graphics chip).
fn encoder() -> Option<ShareSpec> {
    let report = luhave_media::probe_all();
    match report.resolve(VideoCodec::H264, EncoderChoice::Auto) {
        Resolved::Ok { backend, .. } => {
            let vbr = report
                .encoders
                .iter()
                .find(|e| e.codec == VideoCodec::H264 && e.backend == backend)
                .is_some_and(|e| {
                    e.rate_controls
                        .iter()
                        .any(|r| r.mode == "vbr" && r.supported)
                });
            Some(ShareSpec::hd720(backend, vbr))
        }
        Resolved::Unavailable { reason } => {
            assert!(
                std::env::var_os("LUHAVE_EXPECT_NVENC").is_none(),
                "no H.264 encoder: {reason}"
            );
            eprintln!("skipped: no H.264 encoder ({reason})");
            None
        }
    }
}

/// A moving test picture with a tone; `extra_audio` adds a second sound track (like Luhave's
/// separate microphone track) that must not end up in the copy.
fn make_clip(path: &Path, size: &str, rate: u32, secs: u32, extra_audio: bool) {
    let mut c = Command::new(ffmpeg());
    c.args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate={rate}"))
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
    if extra_audio {
        c.args(["-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000"]);
    }
    c.args(["-t", &secs.to_string(), "-map", "0:v", "-map", "1:a"]);
    if extra_audio {
        c.args(["-map", "2:a"]);
    }
    if cfg!(windows) {
        c.args(["-c:v", "h264_mf", "-b:v", "20M"]);
    } else {
        c.args(["-c:v", "libsvtav1", "-preset", "12"]);
    }
    c.args(["-c:a", "aac", "-b:a", "160k"]).arg(path);
    assert!(c.status().expect("run ffmpeg").success());
}

/// FFmpeg's complaints while decoding the whole file (empty = clean).
fn decode_errors(path: &Path) -> String {
    let out = Command::new(ffmpeg())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Number of video frames, counted by decoding.
fn frame_count(path: &Path) -> usize {
    let out = Command::new(ffmpeg())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-f", "framemd5", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .count()
}

#[test]
fn a_1080p60_clip_becomes_720p60_with_the_first_sound_track() {
    let Some(spec) = encoder() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    make_clip(&clip, "1920x1080", 60, 6, true);

    let p = plan(&clip, &spec).unwrap();
    assert_eq!((p.width, p.height, p.fps), (1280, 720, 60), "{p:?}");
    assert!((5_900..=6_200).contains(&p.duration_ms), "{p:?}");

    let out = dir.path().join("share.mp4");
    let mut steps = Vec::new();
    make_copy(
        &clip,
        &out,
        &spec,
        &mut |f| steps.push(f),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(decode_errors(&out), "");
    let info = inspect(&out).unwrap();
    assert_eq!(
        (info.width, info.height),
        (Some(1280), Some(720)),
        "{info:?}"
    );
    assert_eq!(info.video_codec.as_deref(), Some("h264"));
    assert_eq!(info.audio_tracks, 1, "only the mixed track");
    assert!((info.fps.unwrap() - 60.0).abs() < 0.5, "{info:?}");
    assert!((5_900..=6_200).contains(&info.duration_ms), "{info:?}");
    let frames = frame_count(&out);
    assert!(
        (355..=362).contains(&frames),
        "{frames} frames for 6 s at 60 fps"
    );

    // Size near the estimate (encoders hit the average only roughly on 6 seconds of test picture).
    let bytes = std::fs::metadata(&out).unwrap().len();
    let est = p.estimated_bytes;
    assert!(
        bytes > est / 3 && bytes < est * 2,
        "{bytes} bytes, estimated {est}"
    );
    assert!(
        steps.windows(2).all(|w| w[0] <= w[1]),
        "progress only goes up"
    );
    assert_eq!(steps.last().copied(), Some(1.0));
}

#[test]
fn a_30_fps_clip_stays_at_30_and_small_clips_keep_their_size() {
    let Some(spec) = encoder() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    make_clip(&clip, "960x540", 30, 4, false);
    let out = dir.path().join("share.mp4");
    let p = make_copy(&clip, &out, &spec, &mut |_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!((p.width, p.height, p.fps), (960, 540, 30));
    let info = inspect(&out).unwrap();
    assert_eq!((info.width, info.height), (Some(960), Some(540)));
    assert!((info.fps.unwrap() - 30.0).abs() < 0.5, "{info:?}");
    assert_eq!(decode_errors(&out), "");
    let frames = frame_count(&out);
    assert!(
        (118..=122).contains(&frames),
        "{frames} frames for 4 s at 30 fps"
    );
}

#[test]
fn a_1440p_144_fps_clip_becomes_720p60() {
    let Some(spec) = encoder() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    make_clip(&clip, "2560x1440", 144, 3, false);
    let out = dir.path().join("share.mp4");
    let p = make_copy(&clip, &out, &spec, &mut |_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!((p.width, p.height, p.fps), (1280, 720, 60));
    assert_eq!(decode_errors(&out), "");
    let frames = frame_count(&out);
    assert!(
        (178..=182).contains(&frames),
        "{frames} frames for 3 s at 60 fps"
    );
}

#[test]
fn cancelling_stops_with_an_error() {
    let Some(spec) = encoder() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    make_clip(&clip, "1280x720", 30, 2, false);
    let out = dir.path().join("share.mp4");
    let e = make_copy(&clip, &out, &spec, &mut |_| {}, &AtomicBool::new(true)).unwrap_err();
    assert_eq!(e.to_string(), "cancelled");
}
