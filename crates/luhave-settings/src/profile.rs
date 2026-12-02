//! Recording profiles: video/audio encoding parameters, quality presets and file-size
//! estimation.
//!
//! These types describe what the *user asked for*. Whether a given encoder can honour a
//! setting is decided by the encoder capability probe (Phase 3/5), which reports any
//! mismatch to the user instead of silently changing values.

use serde::{Deserialize, Serialize};

/// Video codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

/// Which encoder implementation to use. `Auto` resolves to the best available hardware
/// encoder at startup; the resolved encoder is always shown to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderChoice {
    Auto,
    Nvenc,
    Amf,
    Qsv,
    Vaapi,
    Software,
}

/// Output resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Resolution {
    /// Same as the capture source.
    Native,
    /// Scaled (on the GPU) to a fixed size.
    Fixed { width: u32, height: u32 },
}

/// Rate-control mode. Not every encoder supports every mode; the capability probe
/// decides which modes are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RateControl {
    /// Constant bitrate: predictable size, quality varies with scene complexity.
    Cbr { bitrate_kbps: u32 },
    /// Variable bitrate: average `target_kbps`, peaks capped at `max_kbps`.
    Vbr {
        target_kbps: u32,
        max_kbps: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_kbps: Option<u32>,
    },
    /// Constant quantizer: fixed QP for every frame; size is unpredictable.
    Cqp { qp: u8 },
    /// Constant quality target (NVENC/AMF/QSV style), optional bitrate cap.
    Cq {
        quality: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_kbps: Option<u32>,
    },
    /// Constant rate factor (software encoders).
    Crf { crf: u8 },
}

impl RateControl {
    /// Short machine name, matching the serialized `mode` tag.
    pub fn mode_name(&self) -> &'static str {
        match self {
            Self::Cbr { .. } => "cbr",
            Self::Vbr { .. } => "vbr",
            Self::Cqp { .. } => "cqp",
            Self::Cq { .. } => "cq",
            Self::Crf { .. } => "crf",
        }
    }
}

/// Advanced encoder options. `None` always means "encoder default"; only values the
/// user explicitly set are passed to the encoder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedVideo {
    /// Encoder-specific preset name (e.g. NVENC `p1`..`p7`). Validated against the probe.
    pub preset: Option<String>,
    /// Encoder-specific tuning (e.g. `hq`, `ll`, `ull`).
    pub tune: Option<String>,
    pub b_frames: Option<u8>,
    /// Lookahead depth in frames (0 disables).
    pub lookahead_frames: Option<u16>,
    pub spatial_aq: Option<bool>,
    pub temporal_aq: Option<bool>,
    /// Psycho-visual tuning (software encoders).
    pub psy_tuning: Option<bool>,
    /// Multipass mode (`disabled`, `quarter`, `full` for NVENC).
    pub multipass: Option<String>,
    /// Codec profile (e.g. `high`, `main`, `main10`).
    pub profile: Option<String>,
    /// Codec level (e.g. `4.2`); `None` = auto.
    pub level: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoSettings {
    pub codec: VideoCodec,
    pub encoder: EncoderChoice,
    pub resolution: Resolution,
    pub fps: u32,
    pub rate_control: RateControl,
    /// Keyframe interval in milliseconds. GOP size = fps × interval.
    pub keyframe_interval_ms: u32,
    #[serde(default)]
    pub advanced: AdvancedVideo,
}

impl VideoSettings {
    /// GOP size in frames derived from fps and keyframe interval (at least 1).
    pub fn gop_frames(&self) -> u32 {
        let frames = u64::from(self.fps) * u64::from(self.keyframe_interval_ms) / 1000;
        frames.clamp(1, u64::from(u32::MAX)) as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioCodec {
    Aac,
    Opus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioEncoding {
    pub codec: AudioCodec,
    /// Bitrate per audio track.
    pub bitrate_kbps: u32,
    pub sample_rate: u32,
}

impl Default for AudioEncoding {
    fn default() -> Self {
        Self {
            codec: AudioCodec::Aac,
            bitrate_kbps: 160,
            sample_rate: 48_000,
        }
    }
}

/// A complete, named set of encoding parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingProfile {
    pub id: String,
    pub name: String,
    pub video: VideoSettings,
    #[serde(default)]
    pub audio: AudioEncoding,
}

/// Quality presets. Applying one writes real encoder parameters into a profile; the
/// user can override every value afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityPreset {
    Low,
    Balanced,
    High,
    VeryHigh,
    NearLossless,
}

impl QualityPreset {
    pub const ALL: [QualityPreset; 5] = [
        Self::Low,
        Self::Balanced,
        Self::High,
        Self::VeryHigh,
        Self::NearLossless,
    ];

    /// H.264 bits-per-pixel at 60 fps for the bitrate-based presets.
    fn h264_bpp(self) -> Option<f64> {
        match self {
            Self::Low => Some(0.12),
            Self::Balanced => Some(0.20),
            Self::High => Some(0.30),
            Self::VeryHigh => Some(0.45),
            Self::NearLossless => None,
        }
    }
}

/// Recommended VBR target bitrate (kbps) for a resolution/fps/codec/preset.
///
/// Model: bits-per-pixel scaled by an *effective* frame rate. Above 60 fps consecutive
/// frames are more similar, so bitrate grows sub-linearly (`60 × (fps/60)^0.6`).
/// HEVC and AV1 need roughly 65 % of H.264's bitrate for similar quality.
/// Returns `None` for `NearLossless`, which is quality-based, not bitrate-based.
pub fn recommended_bitrate_kbps(
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    preset: QualityPreset,
) -> Option<u32> {
    let bpp = preset.h264_bpp()?;
    let fps = f64::from(fps.max(1));
    let effective_fps = if fps <= 60.0 {
        fps
    } else {
        60.0 * (fps / 60.0).powf(0.6)
    };
    let codec_factor = match codec {
        VideoCodec::H264 => 1.0,
        VideoCodec::Hevc | VideoCodec::Av1 => 0.65,
    };
    let bps = f64::from(width) * f64::from(height) * effective_fps * bpp * codec_factor;
    // Round to 500 kbps steps for readable numbers.
    let kbps = (bps / 1000.0 / 500.0).round() * 500.0;
    Some(kbps.max(500.0) as u32)
}

/// Rate control a preset applies for a given output size.
pub fn preset_rate_control(
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    preset: QualityPreset,
) -> RateControl {
    match recommended_bitrate_kbps(width, height, fps, codec, preset) {
        Some(target) => RateControl::Vbr {
            target_kbps: target,
            max_kbps: target * 3 / 2,
            min_kbps: None,
        },
        // Near-lossless: very low constant QP. Encoder support is checked by the probe.
        // AV1 quantizers run 0–255 instead of 0–51.
        None => RateControl::Cqp {
            qp: if codec == VideoCodec::Av1 { 60 } else { 16 },
        },
    }
}

/// File size estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SizeEstimate {
    /// Expected size (CBR, or VBR around its target).
    Approx { bytes: u64 },
    /// Only an upper bound is known (quality modes with a bitrate cap).
    AtMost { bytes: u64 },
    /// Quality-based mode without a cap: size depends entirely on content.
    Unknown,
}

/// Container overhead (MP4 boxes, timestamps): ~1 %.
const CONTAINER_OVERHEAD: f64 = 1.01;

fn bytes_for(kbps_total: u64, duration_secs: u64) -> u64 {
    let bytes = kbps_total as f64 * 1000.0 / 8.0 * duration_secs as f64 * CONTAINER_OVERHEAD;
    bytes.round() as u64
}

/// Estimate output size for a recording of `duration_secs` with `audio_tracks` tracks.
pub fn estimate_size(
    profile: &RecordingProfile,
    audio_tracks: u32,
    duration_secs: u64,
) -> SizeEstimate {
    let audio_kbps = u64::from(profile.audio.bitrate_kbps) * u64::from(audio_tracks);
    match profile.video.rate_control {
        RateControl::Cbr { bitrate_kbps } => SizeEstimate::Approx {
            bytes: bytes_for(u64::from(bitrate_kbps) + audio_kbps, duration_secs),
        },
        RateControl::Vbr { target_kbps, .. } => SizeEstimate::Approx {
            bytes: bytes_for(u64::from(target_kbps) + audio_kbps, duration_secs),
        },
        RateControl::Cq {
            max_kbps: Some(max),
            ..
        } => SizeEstimate::AtMost {
            bytes: bytes_for(u64::from(max) + audio_kbps, duration_secs),
        },
        RateControl::Cq { max_kbps: None, .. }
        | RateControl::Cqp { .. }
        | RateControl::Crf { .. } => SizeEstimate::Unknown,
    }
}

/// Durations (seconds) the UI shows estimates for.
pub const ESTIMATE_DURATIONS_SECS: [u64; 6] = [30, 60, 120, 300, 600, 3600];

/// Built-in default profiles.
pub fn default_profiles() -> Vec<RecordingProfile> {
    let make =
        |id: &str, name: &str, w: u32, h: u32, fps: u32, preset: QualityPreset, kf_ms: u32| {
            RecordingProfile {
                id: id.to_owned(),
                name: name.to_owned(),
                video: VideoSettings {
                    codec: VideoCodec::H264,
                    encoder: EncoderChoice::Auto,
                    resolution: Resolution::Fixed {
                        width: w,
                        height: h,
                    },
                    fps,
                    rate_control: preset_rate_control(w, h, fps, VideoCodec::H264, preset),
                    keyframe_interval_ms: kf_ms,
                    advanced: AdvancedVideo::default(),
                },
                audio: AudioEncoding::default(),
            }
        };
    vec![
        // 1 s keyframes for replays: clip starts land within 1 s of the requested time.
        make(
            "replay-balanced-1080p60",
            "Balanced 1080p 60 FPS (Replay)",
            1920,
            1080,
            60,
            QualityPreset::Balanced,
            1000,
        ),
        make(
            "recording-high-1080p60",
            "High Quality 1080p 60 FPS",
            1920,
            1080,
            60,
            QualityPreset::High,
            2000,
        ),
        make(
            "competitive-1080p240",
            "Competitive 1080p 240 FPS",
            1920,
            1080,
            240,
            QualityPreset::Balanced,
            1000,
        ),
        make(
            "high-1440p60",
            "High Quality 1440p 60 FPS",
            2560,
            1440,
            60,
            QualityPreset::High,
            2000,
        ),
        make(
            "high-2160p60",
            "4K High Quality",
            3840,
            2160,
            60,
            QualityPreset::High,
            2000,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitrate_recommendations_are_sane() {
        let b = recommended_bitrate_kbps(1920, 1080, 60, VideoCodec::H264, QualityPreset::Balanced)
            .unwrap();
        assert_eq!(b, 25_000); // 1920*1080*60*0.2 = 24.9 Mbps → 25 Mbps
        let hevc =
            recommended_bitrate_kbps(1920, 1080, 60, VideoCodec::Hevc, QualityPreset::Balanced)
                .unwrap();
        assert!(hevc < b);
        let b240 =
            recommended_bitrate_kbps(1920, 1080, 240, VideoCodec::H264, QualityPreset::Balanced)
                .unwrap();
        assert!(
            b240 > b && b240 < b * 4,
            "high fps grows sub-linearly: {b240}"
        );
        assert!(
            recommended_bitrate_kbps(
                1920,
                1080,
                60,
                VideoCodec::H264,
                QualityPreset::NearLossless
            )
            .is_none()
        );
        // Presets are strictly ordered.
        let mut last = 0;
        for p in [
            QualityPreset::Low,
            QualityPreset::Balanced,
            QualityPreset::High,
            QualityPreset::VeryHigh,
        ] {
            let v = recommended_bitrate_kbps(2560, 1440, 144, VideoCodec::H264, p).unwrap();
            assert!(v > last);
            last = v;
        }
    }

    #[test]
    fn size_estimates() {
        let mut p = default_profiles().remove(0);
        p.video.rate_control = RateControl::Cbr {
            bitrate_kbps: 50_000,
        };
        p.audio.bitrate_kbps = 160;
        // (50_000 + 2*160) kbps * 60 s / 8 = 377.4 MB, plus 1 % overhead.
        match estimate_size(&p, 2, 60) {
            SizeEstimate::Approx { bytes } => assert_eq!(bytes, 381_174_000),
            other => panic!("unexpected {other:?}"),
        }
        p.video.rate_control = RateControl::Cqp { qp: 20 };
        assert_eq!(estimate_size(&p, 1, 60), SizeEstimate::Unknown);
        p.video.rate_control = RateControl::Cq {
            quality: 23,
            max_kbps: Some(10_000),
        };
        assert!(matches!(
            estimate_size(&p, 1, 60),
            SizeEstimate::AtMost { .. }
        ));
    }

    #[test]
    fn gop_from_interval() {
        let p = default_profiles().remove(0);
        assert_eq!(p.video.gop_frames(), 60);
        let mut v = p.video.clone();
        v.keyframe_interval_ms = 0;
        assert_eq!(v.gop_frames(), 1);
    }

    #[test]
    fn rate_control_serializes_tagged() {
        let rc = RateControl::Vbr {
            target_kbps: 1,
            max_kbps: 2,
            min_kbps: None,
        };
        #[derive(Serialize, Deserialize)]
        struct W {
            rc: RateControl,
        }
        let s = toml::to_string(&W { rc }).unwrap();
        assert!(s.contains("mode = \"vbr\""), "{s}");
        let back: W = toml::from_str(&s).unwrap();
        assert_eq!(back.rc, rc);
    }
}
