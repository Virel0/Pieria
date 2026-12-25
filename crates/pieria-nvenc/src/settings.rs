//! What the caller asks of the encoder, checked, and turned into NVENC's configuration. Nothing
//! here calls the driver, so all of it is tested without a GPU.

use std::ptr;

use pieria_core::Limits;

use crate::ffi::codec::{self as union, field};
use crate::ffi::{self, Config, InitializeParams};
use crate::{Codec, Error};

/// What the caller asks of the encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The width of the pictures, in luma samples; even, as 4:2:0 needs.
    pub width: u32,
    /// The height of the pictures, in luma samples; even.
    pub height: u32,
    /// Frames per second, as numerator and denominator.
    pub frame_rate: [u32; 2],
    /// How the encoder spends bits.
    pub rate_control: RateControl,
    /// Pictures per segment: each segment starts with an IDR picture and nothing in it refers
    /// to a picture before it.
    pub gop: u32,
    /// NVIDIA's preset, from 1 (fastest) to 7 (best pictures for the bits).
    pub preset: u8,
    /// What the preset is tuned for.
    pub tuning: Tuning,
    /// Pictures the rate control looks ahead, up to 31; 0 turns lookahead off.
    pub lookahead: u8,
    /// Spatial adaptive quantisation: fewer bits where the eye notices less.
    pub adaptive_quantisation: bool,
    /// The pixels' shape, width to height, to write in the stream's headers; none for
    /// pixels that are square or of a shape nobody said.
    pub sample_aspect_ratio: Option<[u16; 2]>,
}

/// How the encoder spends bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateControl {
    /// Every picture at this quantisation parameter, the bits falling where they may.
    ConstantQp(u8),
    /// A constant bitrate, in bits per second.
    Cbr(u64),
    /// A variable bitrate averaging this many bits per second, peaking at twice that.
    Vbr(u64),
}

impl RateControl {
    /// Its name in a summary: `constant-qp`, `cbr` or `vbr`.
    pub fn name(self) -> &'static str {
        match self {
            Self::ConstantQp(_) => "constant-qp",
            Self::Cbr(_) => "cbr",
            Self::Vbr(_) => "vbr",
        }
    }
}

/// What NVIDIA's preset is tuned for (`NV_ENC_TUNING_INFO`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tuning {
    /// Latency-tolerant encoding, as for files and segments.
    HighQuality,
    /// Low-latency streaming.
    LowLatency,
    /// Ultra-low-latency streaming.
    UltraLowLatency,
}

impl Tuning {
    /// Its name on the command line and in a summary.
    pub fn name(self) -> &'static str {
        match self {
            Self::HighQuality => "high-quality",
            Self::LowLatency => "low-latency",
            Self::UltraLowLatency => "ultra-low-latency",
        }
    }

    fn value(self) -> u32 {
        match self {
            Self::HighQuality => ffi::TUNING_HIGH_QUALITY,
            Self::LowLatency => ffi::TUNING_LOW_LATENCY,
            Self::UltraLowLatency => ffi::TUNING_ULTRA_LOW_LATENCY,
        }
    }
}

/// Pictures past the lookahead the encoder keeps in flight, as the Vulkan encoder does.
pub const IN_FLIGHT: usize = 4;

/// The most bytes an H.264 macroblock takes, 4:2:0 at 8 bits (3,200 bits, H.264 clause A.3.1).
const MAX_MACROBLOCK_BYTES: u64 = 400;
/// Room for a picture's slice headers and SEI beyond its macroblocks.
const PICTURE_HEADROOM: u64 = 64 * 1024;

impl Settings {
    /// Refuses settings no encoder could take, for H.264.
    pub fn check(&self) -> Result<(), Error> {
        self.check_for(Codec::H264)
    }

    /// Refuses settings no encoder could take in `codec`.
    pub fn check_for(&self, codec: Codec) -> Result<(), Error> {
        let side = 2..=codec.max_side();
        if !side.contains(&self.width) || !side.contains(&self.height) {
            return Err(Error::Settings(if codec == Codec::H264 {
                "each side must be from 2 to 4,096"
            } else {
                "each side must be from 2 to 8,192"
            }));
        }
        if !self.width.is_multiple_of(2) || !self.height.is_multiple_of(2) {
            return Err(Error::Settings("4:2:0 needs an even width and height"));
        }
        if self.frame_rate.contains(&0) {
            return Err(Error::Settings(
                "the frame rate must be a positive fraction",
            ));
        }
        if self.gop == 0 {
            return Err(Error::Settings("a segment needs at least one picture"));
        }
        if !(1..=7).contains(&self.preset) {
            return Err(Error::Settings("the preset runs from 1 to 7"));
        }
        if self.lookahead > 31 {
            return Err(Error::Settings("lookahead runs from 0 to 31 pictures"));
        }
        match self.rate_control {
            RateControl::ConstantQp(qp) if qp > codec.max_qp() => {
                Err(Error::Settings(if codec == Codec::H264 {
                    "H.264's QP runs from 0 to 51"
                } else {
                    "H.265's QP runs from 0 to 51"
                }))
            }
            RateControl::Cbr(rate) | RateControl::Vbr(rate)
                if rate == 0 || rate.saturating_mul(2) > u64::from(u32::MAX) =>
            {
                Err(Error::Settings(
                    "the bitrate must be from 1 bit/s to 2,147,483,647 bit/s",
                ))
            }
            _ => Ok(()),
        }
    }

    /// The bytes of one NV12 picture: the luma plane, then the chroma plane at half height.
    pub fn frame_bytes(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 3 / 2
    }

    /// The most bytes one encoded picture may take; the driver claiming more is refused.
    pub fn max_picture_bytes(&self, limits: &Limits) -> Result<usize, Error> {
        let macroblocks = u64::from(self.width.div_ceil(16)) * u64::from(self.height.div_ceil(16));
        let bytes = macroblocks * MAX_MACROBLOCK_BYTES + PICTURE_HEADROOM;
        Ok(limits.allocation(bytes, 0)?)
    }

    /// Pictures that may be in flight at once: the lookahead and [`IN_FLIGHT`] more, so the GPU
    /// encodes some while the others are uploaded and read back.
    pub fn slots(&self) -> usize {
        usize::from(self.lookahead) + IN_FLIGHT
    }

    /// Whether picture `index` (from 0) starts a segment.
    pub fn starts_segment(&self, index: u64) -> bool {
        index.is_multiple_of(u64::from(self.gop.max(1)))
    }

    pub(crate) fn preset_guid(&self) -> ffi::Guid {
        let at = usize::from(self.preset.clamp(1, 7) - 1);
        ffi::PRESETS.get(at).copied().unwrap_or(ffi::PRESETS[3])
    }

    pub(crate) fn tuning_value(&self) -> u32 {
        self.tuning.value()
    }
}

/// An all-zero `NV_ENC_CONFIG`, for the driver to fill in with a preset's values.
pub(crate) const EMPTY_CONFIG: Config = Config {
    version: ffi::CONFIG_VER,
    profile_guid: ffi::Guid {
        data1: 0,
        data2: 0,
        data3: 0,
        data4: [0; 8],
    },
    gop_length: 0,
    frame_interval_p: 0,
    mono_chrome_encoding: 0,
    frame_field_mode: 0,
    mv_precision: 0,
    rc_params: ffi::RcParams {
        version: ffi::RC_PARAMS_VER,
        rate_control_mode: 0,
        const_qp: ffi::Qp {
            inter_p: 0,
            inter_b: 0,
            intra: 0,
        },
        average_bit_rate: 0,
        max_bit_rate: 0,
        vbv_buffer_size: 0,
        vbv_initial_delay: 0,
        flags: 0,
        min_qp: ffi::Qp {
            inter_p: 0,
            inter_b: 0,
            intra: 0,
        },
        max_qp: ffi::Qp {
            inter_p: 0,
            inter_b: 0,
            intra: 0,
        },
        initial_rc_qp: ffi::Qp {
            inter_p: 0,
            inter_b: 0,
            intra: 0,
        },
        temporal_layer_idx_mask: 0,
        temporal_layer_qp: [0; 8],
        target_quality: 0,
        target_quality_lsb: 0,
        lookahead_depth: 0,
        rest: [0; 36],
    },
    h264: ffi::ConfigH264 {
        flags: 0,
        level: 0,
        idr_period: 0,
        rest: [0; 317],
        reserved2: [0; 64],
    },
    reserved: [0; 278],
    reserved2: [0; 64],
};

/// Changes the preset's configuration, as the driver gave it, to encode `settings` in H.264:
/// as [`configure_codec`].
#[cfg(test)]
pub(crate) fn configure(config: &mut Config, settings: &Settings) {
    configure_codec(config, settings, Codec::H264);
}

/// Changes the preset's configuration, as the driver gave it, to encode `settings` in `codec`:
/// its profile, IDR (or AV1 key) then P pictures only in fixed segments, the rate control asked
/// for, and no parameter sets or sequence headers in the pictures (Pieria puts them before each
/// IDR picture itself).
pub(crate) fn configure_codec(config: &mut Config, settings: &Settings, codec: Codec) {
    config.version = ffi::CONFIG_VER;
    config.profile_guid = codec.profile_guid();
    config.gop_length = settings.gop;
    // 1 is IPP...: no B pictures.
    config.frame_interval_p = 1;
    match codec {
        Codec::H264 => {
            config.h264.idr_period = settings.gop;
            config.h264.flags = (config.h264.flags | ffi::H264_DISABLE_SPSPPS)
                & !(ffi::H264_REPEAT_SPSPPS | ffi::H264_OUTPUT_AUD);
        }
        Codec::Hevc | Codec::Hevc10 => configure_hevc(config, settings, codec),
        Codec::Av1 | Codec::Av1_10 => configure_av1(config, settings, codec),
    }
    configure_rate(config, settings);
}

/// H.265: no VPS, SPS or PPS in the pictures and no access unit delimiters; 4:2:0 at the
/// codec's depth.
fn configure_hevc(config: &mut Config, settings: &Settings, codec: Codec) {
    let depth = u32::from(codec.bit_depth() - 8);
    let (chroma_mask, chroma) = field(1, union::HEVC_CHROMA_FORMAT_SHIFT, 2);
    let (depth_mask, depth) = field(depth, union::HEVC_BIT_DEPTH_SHIFT, 3);
    let flags = config.h264.word(union::FLAGS_WORD);
    let cleared =
        flags & !(union::HEVC_REPEAT_SPSPPS | union::HEVC_OUTPUT_AUD | chroma_mask | depth_mask);
    let flags = cleared | union::HEVC_DISABLE_SPSPPS | chroma | depth;
    config.h264.set_word(union::FLAGS_WORD, flags);
    config.h264.set_word(union::IDR_PERIOD_WORD, settings.gop);
}

/// AV1: OBUs in the low overhead format, not annex B; no sequence header in the pictures; 4:2:0
/// at the codec's depth, in and out.
fn configure_av1(config: &mut Config, settings: &Settings, codec: Codec) {
    let depth = u32::from(codec.bit_depth() - 8);
    let (chroma_mask, chroma) = field(1, union::AV1_CHROMA_FORMAT_SHIFT, 2);
    let (input_mask, input) = field(depth, union::AV1_INPUT_BIT_DEPTH_SHIFT, 3);
    let (depth_mask, depth) = field(depth, union::AV1_BIT_DEPTH_SHIFT, 3);
    let flags = config.h264.word(union::FLAGS_WORD);
    let cleared = flags
        & !(union::AV1_ANNEX_B
            | union::AV1_REPEAT_SEQUENCE_HEADER
            | chroma_mask
            | input_mask
            | depth_mask);
    let flags = cleared | union::AV1_DISABLE_SEQUENCE_HEADER | chroma | input | depth;
    config.h264.set_word(union::FLAGS_WORD, flags);
    config.h264.set_word(union::IDR_PERIOD_WORD, settings.gop);
}

/// The rate control asked for, a one-second buffer for CBR and VBR, and lookahead and adaptive
/// quantisation only when asked.
fn configure_rate(config: &mut Config, settings: &Settings) {
    let rc = &mut config.rc_params;
    rc.version = ffi::RC_PARAMS_VER;
    match settings.rate_control {
        RateControl::ConstantQp(qp) => {
            rc.rate_control_mode = ffi::RC_CONSTQP;
            let qp = u32::from(qp);
            rc.const_qp = ffi::Qp {
                inter_p: qp,
                inter_b: qp,
                intra: qp,
            };
        }
        RateControl::Cbr(rate) => {
            rc.rate_control_mode = ffi::RC_CBR;
            rc.average_bit_rate = u32::try_from(rate).unwrap_or(u32::MAX);
            rc.max_bit_rate = rc.average_bit_rate;
        }
        RateControl::Vbr(rate) => {
            rc.rate_control_mode = ffi::RC_VBR;
            rc.average_bit_rate = u32::try_from(rate).unwrap_or(u32::MAX);
            rc.max_bit_rate = rc.average_bit_rate.saturating_mul(2);
        }
    }
    if rc.rate_control_mode != ffi::RC_CONSTQP {
        // A buffer of one second at the peak rate, starting half full, as the Vulkan encoder's.
        rc.vbv_buffer_size = rc.max_bit_rate;
        rc.vbv_initial_delay = rc.max_bit_rate / 2;
    }
    let mut flags = rc.flags & !(ffi::RC_ENABLE_AQ | ffi::RC_ENABLE_LOOKAHEAD);
    if settings.adaptive_quantisation {
        flags |= ffi::RC_ENABLE_AQ;
    }
    rc.lookahead_depth = 0;
    if settings.lookahead > 0 {
        // Without this, lookahead may start extra I pictures at scene cuts; segments stay
        // the length asked for.
        flags |= ffi::RC_ENABLE_LOOKAHEAD | ffi::RC_DISABLE_IADAPT;
        rc.lookahead_depth = u16::from(settings.lookahead);
    }
    rc.flags = flags;
}

/// `NV_ENC_INITIALIZE_PARAMS` for `settings` in H.264, pointing at `config`: as
/// [`initialize_codec_params`].
#[cfg(test)]
pub(crate) fn initialize_params(settings: &Settings, config: *mut Config) -> InitializeParams {
    initialize_codec_params(settings, Codec::H264, config)
}

/// `NV_ENC_INITIALIZE_PARAMS` for `settings` in `codec`, pointing at `config`: synchronous
/// encoding, the driver deciding picture types (Pieria forces each segment's IDR picture).
pub(crate) fn initialize_codec_params(
    settings: &Settings,
    codec: Codec,
    config: *mut Config,
) -> InitializeParams {
    let [sar_width, sar_height] = settings
        .sample_aspect_ratio
        .unwrap_or([1, 1])
        .map(u32::from);
    InitializeParams {
        version: ffi::INITIALIZE_PARAMS_VER,
        encode_guid: codec.guid(),
        preset_guid: settings.preset_guid(),
        encode_width: settings.width,
        encode_height: settings.height,
        dar_width: settings.width.saturating_mul(sar_width),
        dar_height: settings.height.saturating_mul(sar_height),
        frame_rate_num: settings.frame_rate[0],
        frame_rate_den: settings.frame_rate[1],
        enable_encode_async: 0,
        enable_ptd: 1,
        flags: 0,
        priv_data_size: 0,
        priv_data: ptr::null_mut(),
        encode_config: config,
        max_encode_width: settings.width,
        max_encode_height: settings.height,
        max_me_hint_counts: [0; 8],
        tuning_info: settings.tuning_value(),
        buffer_format: 0,
        num_state_buffers: 0,
        output_stats_level: 0,
        reserved: [0; 285],
        reserved2: [0; 64],
    }
}

#[cfg(test)]
pub(crate) mod tests;
