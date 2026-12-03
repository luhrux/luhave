//! First start: measure what this computer can record and suggest a picture size.

use luhave_media::setup::{VideoEncoderSettings, check_settings};
use luhave_media::{Backend, Resolved};
use luhave_settings::{
    AdvancedVideo, AudioEncoding, EncoderChoice, QualityPreset, RecordingProfile, Resolution,
    VideoCodec, VideoSettings, default_profiles, preset_rate_control,
};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::state::AppState;

#[derive(Serialize)]
pub struct SetupOption {
    width: u32,
    height: u32,
    fps: u32,
    /// Measured: pictures per second the encoder managed. `None` if it refused.
    speed_fps: Option<u32>,
    recommended: bool,
    replay: RecordingProfile,
    recording: RecordingProfile,
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SetupCheck {
    /// The encoders are still being tested; ask again when that is done.
    Waiting,
    Failed {
        reason: String,
    },
    Ready {
        backend: Backend,
        options: Vec<SetupOption>,
        /// No size is fast enough to record next to a game without trouble.
        slow: bool,
    },
}

/// Sizes and frame rates to offer, best first. The flag marks those that may be recommended: 4K
/// files are huge.
fn sizes(display: (u32, u32)) -> Vec<(u32, u32, u32, bool)> {
    let (w, h) = (display.0.max(2), display.1.max(2));
    let mut heights: Vec<u32> = [2160, 1440, 1080, 720]
        .into_iter()
        .filter(|x| *x <= h)
        .collect();
    if heights.is_empty() {
        heights.push(h & !1);
    }
    let mut out = Vec::new();
    for (i, height) in heights.iter().copied().enumerate() {
        let width = (u64::from(w) * u64::from(height) / u64::from(h)) as u32 & !1;
        out.push((width, height, 60, height <= 1440));
        // 30 FPS only where it helps slow computers.
        if height <= 1080 || i + 1 == heights.len() {
            out.push((width, height, 30, true));
        }
    }
    out
}

/// How many times faster than real time the encoder has to be. The processor also runs the game.
fn margin(backend: Backend) -> u32 {
    if backend == Backend::Software { 5 } else { 3 }
}

fn recommended(options: &[(bool, u32, Option<u32>)], margin: u32) -> Option<usize> {
    options
        .iter()
        .position(|(may, fps, speed)| *may && speed.is_some_and(|s| s >= fps * margin))
}

fn profile(
    purpose: &str,
    (width, height, fps): (u32, u32, u32),
    quality: QualityPreset,
    keyframe_interval_ms: u32,
) -> RecordingProfile {
    let video = VideoSettings {
        codec: VideoCodec::H264,
        encoder: EncoderChoice::Auto,
        resolution: Resolution::Fixed { width, height },
        fps,
        rate_control: preset_rate_control(width, height, fps, VideoCodec::H264, quality),
        keyframe_interval_ms,
        advanced: AdvancedVideo::default(),
    };
    // The same as one that every copy of Luhave has? Then no second one.
    if let Some(p) = default_profiles().into_iter().find(|p| p.video == video) {
        return p;
    }
    RecordingProfile {
        id: format!("{}-{width}x{height}-{fps}", purpose.to_lowercase()),
        name: format!("{purpose} {height}p {fps} FPS"),
        video,
        audio: AudioEncoding::default(),
    }
}

#[cfg(windows)]
fn display(app: &AppHandle) -> Result<(u32, u32), String> {
    crate::source::screen_size(app)
}

#[cfg(not(windows))]
fn display(_app: &AppHandle) -> Result<(u32, u32), String> {
    Err("Capture is not implemented on this platform yet.".into())
}

fn check(app: &AppHandle) -> SetupCheck {
    let failed = |reason: String| SetupCheck::Failed { reason };
    let Some(report) = app.state::<AppState>().encoders() else {
        return SetupCheck::Waiting;
    };
    let backend = match report.resolve(VideoCodec::H264, EncoderChoice::Auto) {
        Resolved::Ok { backend, .. } => backend,
        Resolved::Unavailable { reason } => return failed(reason),
    };
    let display = match display(app) {
        Ok(d) => d,
        Err(e) => return failed(e),
    };
    let mut found = Vec::new();
    for (width, height, fps, may) in sizes(display) {
        let replay = profile(
            "Replay",
            (width, height, fps),
            QualityPreset::Balanced,
            1000,
        );
        let recording = profile("Recording", (width, height, fps), QualityPreset::High, 2000);
        let v = &recording.video;
        let settings = VideoEncoderSettings {
            codec: v.codec,
            backend,
            fps,
            rate_control: v.rate_control,
            keyframe_interval_ms: v.keyframe_interval_ms,
            advanced: v.advanced.clone(),
        };
        let speed = check_settings(&settings, (width, height))
            .inspect_err(|e| tracing::warn!(width, height, fps, error = %e, "setup: refused"))
            .ok()
            .map(|r| r.speed_fps);
        tracing::info!(width, height, fps, ?speed, "setup: measured");
        found.push((may, replay, recording, (width, height, fps), speed));
    }
    let key: Vec<_> = found.iter().map(|f| (f.0, f.3.2, f.4)).collect();
    let best = recommended(&key, margin(backend));
    // Otherwise the lightest one that works at all.
    let chosen = best.or_else(|| found.iter().rposition(|f| f.4.is_some()));
    SetupCheck::Ready {
        backend,
        slow: best.is_none(),
        options: found
            .into_iter()
            .enumerate()
            .map(
                |(i, (_, replay, recording, (width, height, fps), speed_fps))| SetupOption {
                    width,
                    height,
                    fps,
                    speed_fps,
                    recommended: chosen == Some(i),
                    replay,
                    recording,
                },
            )
            .collect(),
    }
}

#[tauri::command]
pub async fn setup_check(app: AppHandle) -> Result<SetupCheck, String> {
    crate::profiles::blocking(move || check(&app)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fit_the_screen() {
        let s = |w, h| -> Vec<_> {
            sizes((w, h))
                .into_iter()
                .map(|(w, h, f, _)| (w, h, f))
                .collect()
        };
        assert_eq!(
            s(1920, 1080),
            [
                (1920, 1080, 60),
                (1920, 1080, 30),
                (1280, 720, 60),
                (1280, 720, 30)
            ]
        );
        assert_eq!(s(3440, 1440)[..2], [(3440, 1440, 60), (2580, 1080, 60)]);
        assert_eq!(s(1366, 768), [(1280, 720, 60), (1280, 720, 30)]);
        assert_eq!(s(800, 601), [(798, 600, 60), (798, 600, 30)]);
        assert!(!sizes((3840, 2160))[0].3, "4K is offered, not recommended");
    }

    #[test]
    fn recommends_the_best_that_is_fast_enough() {
        let o = [
            (false, 60, Some(900)),
            (true, 60, Some(250)),
            (true, 30, Some(250)),
        ];
        assert_eq!(recommended(&o, 3), Some(1));
        assert_eq!(recommended(&o, 5), Some(2));
        assert_eq!(recommended(&o, 10), None);
        assert_eq!(recommended(&[(true, 60, None)], 3), None);
    }

    #[test]
    fn suggested_profiles_are_valid_and_reuse_the_standard_ones() {
        let p = |s| {
            (
                profile("Replay", s, QualityPreset::Balanced, 1000),
                profile("Recording", s, QualityPreset::High, 2000),
            )
        };
        let (a, b) = p((1920, 1080, 60));
        assert_eq!(a.id, "replay-balanced-1080p60");
        assert_eq!(b.id, "recording-high-1080p60");
        let (a, b) = p((1280, 720, 30));
        assert_eq!(
            (a.name.as_str(), a.id != b.id),
            ("Replay 720p 30 FPS", true)
        );
        assert!(a.issues().is_empty() && b.issues().is_empty());
    }
}
