//! What the tests share: a driver's answers and plans made from them.

use pieria_gpu::encode::{RateControl, Settings};

use super::plan::{Caps, Codec, Plan, plan};
use crate::ffi::enc::{packed, rc};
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
        gop: 60,
    }
}

/// A plan for H.264 at `width` by `height` and constant QP 26 on [`low_power`].
pub(crate) fn h264(width: u32, height: u32) -> Plan {
    let s = settings(width, height, RateControl::ConstantQp(26));
    plan(&s, Codec::H264, &low_power(), false).unwrap_or_else(|e| panic!("{e}"))
}
