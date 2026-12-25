//! What the tests share: a driver's answers and plans made from them.

use pieria_gpu::encode::{RateControl, Settings};

use super::plan::{Caps, Codec, Plan, plan};
use crate::ffi::enc::{packed, prediction, rc};
use crate::ffi::{entrypoint, rt_format};

/// What one driver answered for H.264 High through its low-power entrypoint
/// (`docs/observations/vaapi-encode.md`): constant QP only, every packed header, three list-0
/// references, seven quality levels, 4096x4096 at most.
pub(crate) fn low_power() -> Caps {
    Caps {
        entrypoint: entrypoint::ENC_SLICE_LP,
        rt_formats: rt_format::YUV420 | rt_format::YUV422 | rt_format::YUV444,
        rate_control: rc::CQP,
        packed_headers: packed::SEQUENCE | packed::PICTURE | packed::SLICE | 0x8 | 0x10,
        max_ref_frames: 3,
        quality_range: 7,
        max_width: 4096,
        max_height: 4096,
        hevc_features: crate::ffi::ATTRIB_NOT_SUPPORTED,
        hevc_block_sizes: crate::ffi::ATTRIB_NOT_SUPPORTED,
        prediction_direction: crate::ffi::ATTRIB_NOT_SUPPORTED,
    }
}

/// A driver that offers every rate control and no packed headers.
pub(crate) fn full() -> Caps {
    Caps {
        entrypoint: entrypoint::ENC_SLICE,
        rate_control: rc::CQP | rc::CBR | rc::VBR,
        packed_headers: packed::NONE,
        ..low_power()
    }
}

pub(crate) fn settings(width: u32, height: u32, rate_control: RateControl) -> Settings {
    Settings {
        width,
        height,
        frame_rate: [30, 1],
        rate_control,
        quality_level: 0,
        sample_aspect_ratio: None,
        gop: 60,
    }
}

/// A plan for H.264 at `width` by `height` and constant QP 26 on [`low_power`].
pub(crate) fn h264(width: u32, height: u32) -> Plan {
    let s = settings(width, height, RateControl::ConstantQp(26));
    plan(&s, Codec::H264, &low_power(), false).unwrap_or_else(|e| panic!("{e}"))
}

/// What the same driver answered for H.265 Main and Main 10: 8- and 10-bit 4:2:0 and 4:4:4,
/// and three references in each list; no features or block sizes.
pub(crate) fn hevc_low_power() -> Caps {
    Caps {
        rt_formats: rt_format::YUV420
            | rt_format::YUV444
            | rt_format::YUV420_10
            | rt_format::YUV444_10,
        max_ref_frames: 3 | 3 << 16,
        max_width: 8192,
        max_height: 8192,
        ..low_power()
    }
}

/// A plan for `codec` (H.265) at `width` by `height` and constant QP 30 on
/// [`hevc_low_power`].
pub(crate) fn hevc(codec: Codec, width: u32, height: u32) -> Plan {
    let s = settings(width, height, RateControl::ConstantQp(30));
    plan(&s, codec, &hevc_low_power(), false).unwrap_or_else(|e| panic!("{e}"))
}

/// The same driver with its HuC firmware loaded, as it answered
/// `VAConfigAttribPredictionDirection` for H.265 there: earlier pictures, both lists filled.
pub(crate) fn hevc_both_lists() -> Caps {
    Caps {
        prediction_direction: prediction::PREVIOUS | prediction::BI_NOT_EMPTY,
        ..hevc_low_power()
    }
}

/// A plan as [`hevc`] makes, on [`hevc_both_lists`]: inter pictures as low-delay B pictures.
pub(crate) fn hevc_low_delay_b(codec: Codec, width: u32, height: u32) -> Plan {
    let s = settings(width, height, RateControl::ConstantQp(30));
    plan(&s, codec, &hevc_both_lists(), false).unwrap_or_else(|e| panic!("{e}"))
}
