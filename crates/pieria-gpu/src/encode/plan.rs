//! Planning an encode: [`Settings`] against what a device's driver answered, checked as every
//! codec needs, then each codec's level, buffers and tools, or the reason they don't fit.

use super::{
    Codec, EncodeError, EncoderCaps, FEEDBACK_NEEDED, H265Caps, Plan, RateControl, Settings, av1,
    h264, h265, unsupported,
};

/// The largest granularity or alignment taken from a driver; answers above it are refused
/// rather than trusted to size buffers and pictures.
const MAX_GRANULARITY: u32 = 64;
const MAX_ALIGNMENT: u64 = 1 << 20;

/// The most bytes an H.264 macroblock takes, 4:2:0 at 8 bits (3,200 bits, H.264 clause A.3.1),
/// rounded up to leave room for slice headers.
const MAX_MACROBLOCK_BYTES: u64 = 400;
/// Room for a picture's headers and SEI beyond its macroblocks.
const PICTURE_HEADROOM: u64 = 64 * 1024;

/// The widest and tallest picture H.264 allows, in samples: 1,055 macroblocks, the square root
/// of eight times level 6.2's largest frame (clause A.3.1). It also keeps the arithmetic on
/// sizes far from overflowing.
const MAX_SIZE: u32 = 1_055 * 16;

/// Plans `settings` in H.264 for a device whose encoder answered `caps`, or says why it can't
/// take them.
pub fn plan(settings: &Settings, caps: &EncoderCaps) -> Result<Plan, EncodeError> {
    plan_for(Codec::H264, settings, caps, &H265Caps::default())
}

/// Plans `settings` in `codec` for a device whose encoder answered `caps` (and for H.265
/// `h265`), or says why it can't take them. AV1 is planned by [`plan_av1`].
pub fn plan_for(
    codec: Codec,
    settings: &Settings,
    caps: &EncoderCaps,
    h265: &H265Caps,
) -> Result<Plan, EncodeError> {
    if codec.is_av1() {
        return Err(unsupported(
            "AV1 is planned with the driver's AV1 answers".to_owned(),
        ));
    }
    let base = base(codec, settings, caps)?;
    let coded_extent = base.coded_extent;
    let gop = u64::from(settings.gop);
    let (level, bytes, log2_max_poc_lsb, tools) = if codec.is_hevc() {
        let level = h265::level(
            coded_extent,
            settings.frame_rate,
            base.max_bitrate,
            caps.max_level,
        )?;
        let raw = Codec::Hevc.picture_bytes(coded_extent[0], coded_extent[1]);
        let tools = h265::tools(h265)?;
        (
            level,
            2 * raw + PICTURE_HEADROOM,
            h264::log2_at_least(gop),
            Some(tools),
        )
    } else {
        let macroblocks = u64::from(coded_extent[0] / 16) * u64::from(coded_extent[1] / 16);
        let level = h264::level(
            coded_extent,
            settings.frame_rate,
            base.max_bitrate,
            caps.max_level,
        )?;
        let bytes = macroblocks * MAX_MACROBLOCK_BYTES + PICTURE_HEADROOM;
        (level, bytes, h264::log2_at_least(2 * gop), None)
    };
    Ok(Plan {
        codec,
        settings: *settings,
        coded_extent,
        level,
        max_bitrate: base.max_bitrate,
        log2_max_frame_num: h264::log2_at_least(gop),
        log2_max_poc_lsb,
        bitstream_capacity: bytes.next_multiple_of(base.alignment),
        h265: tools,
        av1: None,
    })
}

/// Plans `settings` in AV1 (`codec` [`Codec::Av1`] or [`Codec::Av1_10`]) for a device whose
/// encoder answered `caps` and `av1`, or says why it can't take them. Frames are coded at the
/// picture's own size ([`Plan::picture_extent`]), which must be within the device's sizes and
/// one it won't enlarge ([`av1::check_alignment`]); pictures are allocated at `coded_extent` as
/// for the other codecs. The level is annex A's lowest that the picture, frame rate and peak
/// bitrate fit (under a constant quantizer, the most bits the level itself allows,
/// [`av1::level`]); a frame's bitstream may take twice the 8-bit picture's own size and room for
/// headers, past what annex A's compression ratio of 0.8 allows at any level.
pub fn plan_av1(
    codec: Codec,
    settings: &Settings,
    caps: &EncoderCaps,
    av1: &av1::Av1Caps,
) -> Result<Plan, EncodeError> {
    if !codec.is_av1() {
        return Err(unsupported(
            "only AV1 is planned with AV1's answers".to_owned(),
        ));
    }
    if settings.gop > av1::MOST_FRAMES {
        return Err(EncodeError::Invalid(
            "an AV1 segment holds at most 128 pictures here, each within 127 of its key frame",
        ));
    }
    let base = base(codec, settings, caps)?;
    let size = [settings.width, settings.height];
    if size[0] < caps.min_extent[0] || size[1] < caps.min_extent[1] {
        return Err(unsupported(format!(
            "a {}x{} picture is smaller than the device's {}x{}",
            size[0], size[1], caps.min_extent[0], caps.min_extent[1]
        )));
    }
    av1::check_alignment(size, av1)?;
    let tools = av1::tools(av1)?;
    let peak = match settings.rate_control {
        RateControl::ConstantQp(_) => None,
        RateControl::Cbr(_) | RateControl::Vbr(_) => Some(base.max_bitrate),
    };
    let level = av1::level(size, settings.frame_rate, peak, caps.max_level)?;
    let raw = Codec::Av1.picture_bytes(base.coded_extent[0], base.coded_extent[1]);
    Ok(Plan {
        codec,
        settings: *settings,
        coded_extent: base.coded_extent,
        level,
        max_bitrate: base.max_bitrate,
        log2_max_frame_num: h264::log2_at_least(u64::from(settings.gop)),
        log2_max_poc_lsb: h264::log2_at_least(u64::from(settings.gop)),
        bitstream_capacity: (2 * raw + PICTURE_HEADROOM).next_multiple_of(base.alignment),
        h265: None,
        av1: Some(tools),
    })
}

/// What every codec's plan shares: the coded size, the peak bitrate and the bitstream alignment.
struct Base {
    coded_extent: [u32; 2],
    max_bitrate: u64,
    alignment: u64,
}

/// Checks `settings` against `caps` as every codec needs: the size rounded up to whole
/// macroblocks and the device's granularity, within its sizes; two DPB slots and a reference;
/// the feedback Pieria reads; and the rate control.
fn base(codec: Codec, settings: &Settings, caps: &EncoderCaps) -> Result<Base, EncodeError> {
    check_settings(codec, settings)?;
    let unit = |axis: usize| {
        let picture = caps.picture_granularity.get(axis).copied().unwrap_or(1);
        let input = caps.input_granularity.get(axis).copied().unwrap_or(1);
        granularity(picture.max(input))
    };
    let (unit_w, unit_h) = (unit(0)?, unit(1)?);
    let coded_extent = [
        settings.width.next_multiple_of(unit_w),
        settings.height.next_multiple_of(unit_h),
    ];
    let fits = |axis: usize| {
        let size = coded_extent.get(axis).copied().unwrap_or(0);
        let min = caps.min_extent.get(axis).copied().unwrap_or(u32::MAX);
        let max = caps.max_extent.get(axis).copied().unwrap_or(0);
        (min..=max).contains(&size)
    };
    if !fits(0) || !fits(1) {
        return Err(unsupported(format!(
            "a {}x{} picture is outside the device's sizes, {}x{} to {}x{}",
            coded_extent[0],
            coded_extent[1],
            caps.min_extent[0],
            caps.min_extent[1],
            caps.max_extent[0],
            caps.max_extent[1]
        )));
    }
    if caps.max_dpb_slots < 2 || caps.max_active_references < 1 || caps.max_p_references < 1 {
        return Err(unsupported(
            "the device can't keep a reference picture for P pictures".to_owned(),
        ));
    }
    if caps.feedback_flags & FEEDBACK_NEEDED != FEEDBACK_NEEDED {
        return Err(unsupported(
            "the device doesn't say where each picture's bitstream is".to_owned(),
        ));
    }
    let max_bitrate = rate_control(settings, caps)?;
    let alignment =
        alignment(caps.bitstream_size_alignment)?.max(alignment(caps.bitstream_offset_alignment)?);
    Ok(Base {
        coded_extent,
        max_bitrate,
        alignment,
    })
}

/// Refuses settings no encoder of `codec` could take.
fn check_settings(codec: Codec, s: &Settings) -> Result<(), EncodeError> {
    let size = |v: u32| v != 0 && v.is_multiple_of(2) && v <= MAX_SIZE;
    if !size(s.width) || !size(s.height) {
        return Err(EncodeError::Invalid(
            "the width and height must be even, and from 2 to 16,880",
        ));
    }
    let [num, den] = s.frame_rate;
    // The VUI's time_scale is twice the numerator and must fit 32 bits.
    if num == 0 || den == 0 || num > i32::MAX as u32 {
        return Err(EncodeError::Invalid(
            "the frame rate must be a positive fraction",
        ));
    }
    if s.gop == 0 {
        return Err(EncodeError::Invalid(
            "a segment must have at least one picture",
        ));
    }
    match s.rate_control {
        RateControl::ConstantQp(qp) if qp > 51 && !codec.is_av1() => Err(EncodeError::Invalid(
            "H.264's and H.265's QP run from 0 to 51",
        )),
        RateControl::Cbr(0) | RateControl::Vbr(0) => {
            Err(EncodeError::Invalid("the bitrate must be more than zero"))
        }
        _ => Ok(()),
    }
}

/// The peak bitrate for `settings`' rate control, or why the device can't do it.
fn rate_control(settings: &Settings, caps: &EncoderCaps) -> Result<u64, EncodeError> {
    let rc = settings.rate_control;
    if caps.rate_control_modes & rc.mode() == 0 {
        return Err(unsupported(format!(
            "the device doesn't offer {} rate control",
            rc.name()
        )));
    }
    if settings.quality_level >= caps.max_quality_levels {
        return Err(unsupported(format!(
            "quality level {} is past the device's {} levels",
            settings.quality_level, caps.max_quality_levels
        )));
    }
    match rc {
        RateControl::ConstantQp(qp) => {
            if (caps.min_qp..=caps.max_qp).contains(&i32::from(qp)) {
                Ok(0)
            } else {
                Err(unsupported(format!(
                    "QP {qp} is outside the device's {} to {}",
                    caps.min_qp, caps.max_qp
                )))
            }
        }
        RateControl::Cbr(bitrate) | RateControl::Vbr(bitrate) if bitrate > caps.max_bitrate => {
            Err(unsupported(format!(
                "{bitrate} bit/s is past the device's {} bit/s",
                caps.max_bitrate
            )))
        }
        RateControl::Cbr(bitrate) => Ok(bitrate),
        RateControl::Vbr(bitrate) => Ok(bitrate.saturating_mul(2).min(caps.max_bitrate)),
    }
}

/// A driver's granularity as a size to round up to: at least a macroblock, a power of two no
/// larger than [`MAX_GRANULARITY`], so the largest of several is a multiple of each.
fn granularity(value: u32) -> Result<u32, EncodeError> {
    let value = value.max(16);
    if value > MAX_GRANULARITY || !value.is_power_of_two() {
        return Err(unsupported(format!(
            "the device's picture granularity of {value} isn't one Pieria takes"
        )));
    }
    Ok(value)
}

/// A driver's bitstream alignment, refused unless a power of two no larger than
/// [`MAX_ALIGNMENT`].
fn alignment(value: u64) -> Result<u64, EncodeError> {
    let value = value.max(1);
    if value > MAX_ALIGNMENT || !value.is_power_of_two() {
        return Err(unsupported(format!(
            "the device's bitstream alignment of {value} isn't one Pieria takes"
        )));
    }
    Ok(value)
}
