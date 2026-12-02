//! Encoder backends and the translation of user settings into concrete FFmpeg encoder
//! parameters. This mapping is the single source of truth: the capability probe and the
//! real encoder both use it, so "the probe said CBR works" means exactly the parameters
//! that will be used for recording.

use luhave_settings::{EncoderChoice, RateControl, VideoCodec};
use serde::Serialize;

/// Hardware/software encoder families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    Nvenc,
    Amf,
    Qsv,
    Vaapi,
    Software,
}

impl Backend {
    /// Order used when the user chooses "Auto": hardware first.
    pub const AUTO_ORDER: [Backend; 5] = [
        Self::Nvenc,
        Self::Amf,
        Self::Qsv,
        Self::Vaapi,
        Self::Software,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Nvenc => "NVIDIA NVENC",
            Self::Amf => "AMD AMF",
            Self::Qsv => "Intel Quick Sync",
            Self::Vaapi => "VA-API",
            Self::Software => "Software (CPU)",
        }
    }

    pub fn from_choice(choice: EncoderChoice) -> Option<Self> {
        match choice {
            EncoderChoice::Auto => None,
            EncoderChoice::Nvenc => Some(Self::Nvenc),
            EncoderChoice::Amf => Some(Self::Amf),
            EncoderChoice::Qsv => Some(Self::Qsv),
            EncoderChoice::Vaapi => Some(Self::Vaapi),
            EncoderChoice::Software => Some(Self::Software),
        }
    }

    pub fn is_hardware(self) -> bool {
        self != Self::Software
    }
}

/// FFmpeg encoder name for a codec/backend pair, or why there is none.
pub fn ffmpeg_encoder_name(
    codec: VideoCodec,
    backend: Backend,
) -> Result<&'static str, &'static str> {
    use Backend::*;
    use VideoCodec::*;
    Ok(match (codec, backend) {
        (H264, Nvenc) => "h264_nvenc",
        (Hevc, Nvenc) => "hevc_nvenc",
        (Av1, Nvenc) => "av1_nvenc",
        (H264, Amf) => "h264_amf",
        (Hevc, Amf) => "hevc_amf",
        (Av1, Amf) => "av1_amf",
        (H264, Qsv) => "h264_qsv",
        (Hevc, Qsv) => "hevc_qsv",
        (Av1, Qsv) => "av1_qsv",
        (H264, Vaapi) => "h264_vaapi",
        (Hevc, Vaapi) => "hevc_vaapi",
        (Av1, Vaapi) => "av1_vaapi",
        (H264, Software) => "libopenh264",
        (Av1, Software) => "libsvtav1",
        (Hevc, Software) => {
            return Err(
                "No software HEVC encoder is bundled: the common one (x265) is GPL-licensed, which is incompatible with Luhave's license. Use a hardware encoder or H.264/AV1.",
            );
        }
    })
}

/// Concrete parameters for one rate-control configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RcParams {
    /// `AVCodecContext.bit_rate` (bits/s); 0 = unset.
    pub bit_rate: i64,
    /// `AVCodecContext.rc_max_rate` (bits/s); 0 = unset.
    pub max_rate: i64,
    /// `AVCodecContext.rc_buffer_size` (bits); 0 = unset.
    pub buffer_size: i32,
    /// `AVCodecContext.global_quality`; `None` = unset.
    pub global_quality: Option<i32>,
    /// Set `AV_CODEC_FLAG_QSCALE`.
    pub qscale_flag: bool,
    /// Encoder-private options (`AVDictionary`).
    pub options: Vec<(&'static str, String)>,
}

fn kbps(v: u32) -> i64 {
    i64::from(v) * 1000
}

/// Valid quantizer/quality values. A CQ of 0 means "automatic" to NVENC, so it is excluded.
pub fn quality_range(codec: VideoCodec, rc: &RateControl) -> std::ops::RangeInclusive<u8> {
    let start = u8::from(matches!(rc, RateControl::Cq { .. }));
    match (codec, rc) {
        (VideoCodec::Av1, RateControl::Cqp { .. }) => start..=255,
        (VideoCodec::Av1, _) => start..=63,
        _ => start..=51,
    }
}

/// Translate a rate-control setting for a backend. `Err` explains why the mode does not
/// exist for that encoder family. A successful mapping still has to pass the probe.
pub fn rate_control_params(
    backend: Backend,
    codec: VideoCodec,
    rc: &RateControl,
) -> Result<RcParams, String> {
    let mut p = RcParams::default();
    let unsupported = |what: &str| Err(format!("{} does not offer {what}", backend.display_name()));
    if let RateControl::Vbr {
        min_kbps: Some(_), ..
    } = rc
    {
        // FFmpeg's hardware encoders ignore a minimum; accepting it would drop it silently.
        return unsupported("a minimum bitrate");
    }
    if let RateControl::Cqp { qp: q }
    | RateControl::Cq { quality: q, .. }
    | RateControl::Crf { crf: q } = *rc
    {
        let range = quality_range(codec, rc);
        if !range.contains(&q) {
            return Err(format!(
                "{} needs a value from {} to {} for {}",
                rc.mode_name().to_uppercase(),
                range.start(),
                range.end(),
                crate::probe::codec_name(codec)
            ));
        }
    }
    match (backend, *rc) {
        // ---- NVIDIA NVENC ---------------------------------------------------------
        (Backend::Nvenc, RateControl::Cbr { bitrate_kbps }) => {
            p.bit_rate = kbps(bitrate_kbps);
            p.max_rate = p.bit_rate;
            p.buffer_size = (p.bit_rate).min(i64::from(i32::MAX)) as i32; // 1 s VBV
            p.options.push(("rc", "cbr".into()));
        }
        (
            Backend::Nvenc,
            RateControl::Vbr {
                target_kbps,
                max_kbps,
                ..
            },
        ) => {
            p.bit_rate = kbps(target_kbps);
            p.max_rate = kbps(max_kbps);
            p.options.push(("rc", "vbr".into()));
        }
        (Backend::Nvenc, RateControl::Cqp { qp }) => {
            p.options.push(("rc", "constqp".into()));
            p.options.push(("qp", qp.to_string()));
        }
        (Backend::Nvenc, RateControl::Cq { quality, max_kbps }) => {
            // NVENC "constant quality" = VBR with a CQ target and no average bitrate.
            p.options.push(("rc", "vbr".into()));
            p.options.push(("cq", quality.to_string()));
            // Without a maximum NVENC limits the bitrate to its automatic level by itself
            // (measured: about 18 Mbps for HEVC 1080p60). "No cap" has to mean none, so ask for
            // the most these codecs' highest level allows. Not verified for AV1 (no hardware).
            let no_cap = if codec == VideoCodec::Av1 {
                0
            } else {
                800_000_000
            };
            p.max_rate = max_kbps.map(kbps).unwrap_or(no_cap);
        }
        (Backend::Nvenc, RateControl::Crf { .. }) => return unsupported("CRF (use CQ instead)"),

        // ---- AMD AMF ---------------------------------------------------------------
        (Backend::Amf, RateControl::Cbr { bitrate_kbps }) => {
            p.bit_rate = kbps(bitrate_kbps);
            p.max_rate = p.bit_rate;
            p.options.push(("rc", "cbr".into()));
        }
        (
            Backend::Amf,
            RateControl::Vbr {
                target_kbps,
                max_kbps,
                ..
            },
        ) => {
            p.bit_rate = kbps(target_kbps);
            p.max_rate = kbps(max_kbps);
            p.options.push(("rc", "vbr_peak".into()));
        }
        (Backend::Amf, RateControl::Cqp { qp }) => {
            p.options.push(("rc", "cqp".into()));
            for k in ["qp_i", "qp_p"] {
                p.options.push((k, qp.to_string()));
            }
            if codec == VideoCodec::H264 {
                p.options.push(("qp_b", qp.to_string()));
            }
        }
        (Backend::Amf, RateControl::Cq { quality, max_kbps }) => {
            p.options.push(("rc", "qvbr".into()));
            p.options.push(("qvbr_quality_level", quality.to_string()));
            p.max_rate = max_kbps.map(kbps).unwrap_or(0);
        }
        (Backend::Amf, RateControl::Crf { .. }) => return unsupported("CRF (use CQ instead)"),

        // ---- Intel Quick Sync (rate control is selected by which fields are set) ------
        (Backend::Qsv, RateControl::Cbr { bitrate_kbps }) => {
            p.bit_rate = kbps(bitrate_kbps);
            p.max_rate = p.bit_rate;
        }
        (
            Backend::Qsv,
            RateControl::Vbr {
                target_kbps,
                max_kbps,
                ..
            },
        ) => {
            p.bit_rate = kbps(target_kbps);
            p.max_rate = kbps(max_kbps);
        }
        (Backend::Qsv, RateControl::Cqp { qp }) => {
            p.qscale_flag = true;
            p.global_quality = Some(i32::from(qp) * ffmpeg_sys_next::FF_QP2LAMBDA);
        }
        (
            Backend::Qsv,
            RateControl::Cq {
                quality,
                max_kbps: None,
            },
        ) => {
            // ICQ: quality target without bitrate.
            p.global_quality = Some(i32::from(quality));
        }
        (
            Backend::Qsv,
            RateControl::Cq {
                max_kbps: Some(_), ..
            },
        ) => {
            return unsupported("a bitrate cap together with constant quality");
        }
        (Backend::Qsv, RateControl::Crf { .. }) => return unsupported("CRF (use CQ instead)"),

        // ---- VA-API -----------------------------------------------------------------
        (Backend::Vaapi, RateControl::Cbr { bitrate_kbps }) => {
            p.bit_rate = kbps(bitrate_kbps);
            p.max_rate = p.bit_rate;
            p.options.push(("rc_mode", "CBR".into()));
        }
        (
            Backend::Vaapi,
            RateControl::Vbr {
                target_kbps,
                max_kbps,
                ..
            },
        ) => {
            p.bit_rate = kbps(target_kbps);
            p.max_rate = kbps(max_kbps);
            p.options.push(("rc_mode", "VBR".into()));
        }
        (Backend::Vaapi, RateControl::Cqp { qp }) => {
            p.options.push(("rc_mode", "CQP".into()));
            p.global_quality = Some(i32::from(qp));
        }
        (Backend::Vaapi, RateControl::Cq { quality, max_kbps }) => {
            p.options.push((
                "rc_mode",
                if max_kbps.is_some() { "QVBR" } else { "ICQ" }.into(),
            ));
            p.global_quality = Some(i32::from(quality));
            p.max_rate = max_kbps.map(kbps).unwrap_or(0);
        }
        (Backend::Vaapi, RateControl::Crf { .. }) => return unsupported("CRF (use CQ instead)"),

        // ---- Software ---------------------------------------------------------------
        (Backend::Software, rc) => match (codec, rc) {
            (VideoCodec::H264, RateControl::Cbr { bitrate_kbps }) => {
                // OpenH264 only knows a bitrate target ("bitrate" mode); there is no VBR peak.
                p.bit_rate = kbps(bitrate_kbps);
                p.options.push(("rc_mode", "bitrate".into()));
            }
            (VideoCodec::H264, RateControl::Cqp { qp }) => {
                p.options.push(("rc_mode", "off".into()));
                p.options.push(("qmin", qp.to_string()));
                p.options.push(("qmax", qp.to_string()));
            }
            (VideoCodec::H264, _) => return Err("OpenH264 supports only CBR and CQP".into()),
            (VideoCodec::Av1, RateControl::Crf { crf }) => p.options.push(("crf", crf.to_string())),
            (VideoCodec::Av1, RateControl::Vbr { .. }) => {
                // SVT-AV1's VBR cannot cap peaks ("Max Bitrate only supported with CRF mode").
                // Dropping the user's maximum silently is not acceptable, so VBR is unavailable.
                return Err("SVT-AV1's VBR cannot limit peak bitrate; use CBR or CRF".into());
            }
            (VideoCodec::Av1, RateControl::Cbr { bitrate_kbps }) => {
                // SVT-AV1 supports CBR only with the low-delay prediction structure.
                p.bit_rate = kbps(bitrate_kbps);
                p.max_rate = p.bit_rate;
                p.options.push(("svtav1-params", "pred-struct=1".into()));
            }
            (VideoCodec::Av1, RateControl::Cqp { qp }) => p.options.push(("qp", qp.to_string())),
            (VideoCodec::Av1, RateControl::Cq { .. }) => {
                return Err("SVT-AV1 uses CRF instead of CQ".into());
            }
            (VideoCodec::Hevc, _) => {
                return Err(ffmpeg_encoder_name(codec, backend)
                    .err()
                    .unwrap_or("")
                    .into());
            }
        },
    }
    Ok(p)
}

/// Representative settings used to test each rate-control mode during the probe.
pub fn probe_rate_controls() -> [RateControl; 5] {
    [
        RateControl::Cbr {
            bitrate_kbps: 8_000,
        },
        RateControl::Vbr {
            target_kbps: 8_000,
            max_kbps: 12_000,
            min_kbps: None,
        },
        RateControl::Cqp { qp: 23 },
        RateControl::Cq {
            quality: 23,
            max_kbps: None,
        },
        RateControl::Crf { crf: 30 },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(
            ffmpeg_encoder_name(VideoCodec::Hevc, Backend::Nvenc),
            Ok("hevc_nvenc")
        );
        assert!(ffmpeg_encoder_name(VideoCodec::Hevc, Backend::Software).is_err());
    }

    #[test]
    fn nvenc_cbr_mapping_is_exact() {
        let p = rate_control_params(
            Backend::Nvenc,
            VideoCodec::H264,
            &RateControl::Cbr {
                bitrate_kbps: 50_000,
            },
        )
        .unwrap();
        assert_eq!(p.bit_rate, 50_000_000);
        assert_eq!(p.max_rate, 50_000_000);
        assert!(p.options.contains(&("rc", "cbr".into())));
    }

    #[test]
    fn unsupported_modes_explain_why() {
        let e = rate_control_params(
            Backend::Nvenc,
            VideoCodec::H264,
            &RateControl::Crf { crf: 20 },
        )
        .unwrap_err();
        assert!(e.contains("NVENC"), "{e}");
        assert!(
            rate_control_params(
                Backend::Software,
                VideoCodec::Hevc,
                &RateControl::Cbr { bitrate_kbps: 1 }
            )
            .is_err()
        );
    }

    #[test]
    fn qsv_cqp_uses_lambda_scale() {
        let p = rate_control_params(Backend::Qsv, VideoCodec::H264, &RateControl::Cqp { qp: 20 })
            .unwrap();
        assert!(p.qscale_flag);
        assert_eq!(p.global_quality, Some(20 * 118));
    }
}
