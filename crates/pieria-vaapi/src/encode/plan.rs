//! Joining what the caller asks with what a driver answered: the [`Plan`] an encoder carries
//! out, or why the driver can't. Nothing here calls libva; the driver's answers are untrusted
//! values like a file's.

use pieria_gpu::encode::{RateControl, Settings, level, log2_at_least};

use super::error::{EncodeError, unsupported};
use super::hevc::tools::{self, Tools};
use crate::ffi::enc::{packed, prediction, rc};
use crate::ffi::{ATTRIB_NOT_SUPPORTED, FOURCC_NV12, FOURCC_P010, entrypoint, profile, rt_format};

/// The codecs Pieria encodes through VA-API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Codec {
    /// H.264 High profile, 4:2:0, 8-bit.
    H264,
    /// H.265 Main profile, 4:2:0, 8-bit, from NV12.
    Hevc,
    /// H.265 Main 10 profile, 4:2:0, 10-bit, from P010.
    Hevc10,
}

impl Codec {
    /// The `VAProfile` asked for.
    pub(crate) fn profile(self) -> i32 {
        match self {
            Self::H264 => profile::H264_HIGH,
            Self::Hevc => profile::HEVC_MAIN,
            Self::Hevc10 => profile::HEVC_MAIN_10,
        }
    }

    /// The `VA_RT_FORMAT_*` of the pictures.
    pub(crate) fn rt_format(self) -> u32 {
        match self {
            Self::H264 | Self::Hevc => rt_format::YUV420,
            Self::Hevc10 => rt_format::YUV420_10,
        }
    }

    /// The image format pictures are uploaded in: NV12, or P010 at 10 bits.
    pub(crate) fn fourcc(self) -> u32 {
        match self {
            Self::H264 | Self::Hevc => FOURCC_NV12,
            Self::Hevc10 => FOURCC_P010,
        }
    }

    /// Its name in the summary.
    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc | Self::Hevc10 => "h265",
        }
    }

    /// Bytes per sample of the pictures: 1 for NV12, 2 for P010.
    pub fn sample_bytes(self) -> u32 {
        match self {
            Self::H264 | Self::Hevc => 1,
            Self::Hevc10 => 2,
        }
    }

    /// Whether it's H.265.
    pub(crate) fn is_hevc(self) -> bool {
        matches!(self, Self::Hevc | Self::Hevc10)
    }
}

/// Who writes the parameter sets and slice headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Headers {
    /// Pieria writes them and hands them to the driver as packed headers.
    Pieria,
    /// Pieria writes the parameter sets as packed headers, and the driver the slice headers,
    /// with the QP its rate control picked for each picture.
    ParameterSets,
    /// The driver writes them from the parameter buffers, as it does when it takes no packed
    /// headers. Parameter sets it writes are checked and kept; where it writes none, Pieria
    /// writes them from the same parameters and puts them before each IDR picture.
    Driver,
}

impl Headers {
    /// Its name in the summary: `pieria`, `parameter-sets` or `driver`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pieria => "pieria",
            Self::ParameterSets => "parameter-sets",
            Self::Driver => "driver",
        }
    }
}

/// What a driver answered for one profile and encoding entrypoint: `VAConfigAttrib*` values,
/// [`ATTRIB_NOT_SUPPORTED`] where it gave none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Caps {
    /// `VAEntrypointEncSlice` or `VAEntrypointEncSliceLP`.
    pub(crate) entrypoint: i32,
    pub(crate) rt_formats: u32,
    pub(crate) rate_control: u32,
    pub(crate) packed_headers: u32,
    pub(crate) max_ref_frames: u32,
    pub(crate) quality_range: u32,
    pub(crate) max_width: u32,
    pub(crate) max_height: u32,
    /// `VAConfigAttribEncHEVCFeatures` and `VAConfigAttribEncHEVCBlockSizes`, for H.265.
    pub(crate) hevc_features: u32,
    pub(crate) hevc_block_sizes: u32,
    /// `VAConfigAttribPredictionDirection`: `VA_PREDICTION_DIRECTION_*` bits.
    pub(crate) prediction_direction: u32,
}

/// How [`Settings`] are carried out on a driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// The settings planned for.
    pub settings: Settings,
    /// The codec.
    pub codec: Codec,
    /// The size encoded: the picture rounded up to whole macroblocks (H.264) or minimum coding
    /// blocks (H.265); the sequence parameter set crops it back to the picture.
    pub coded_extent: [u32; 2],
    /// The level the stream declares: H.264's `level_idc` (ten times the level) or H.265's
    /// `general_level_idc` (thirty times), the lowest the picture size, frame rate and bitrate
    /// fit.
    pub level_idc: u8,
    /// The peak bitrate for rate control, in bits per second; 0 for constant QP.
    pub max_bitrate: u64,
    /// `log2_max_frame_num_minus4 + 4`: enough that `frame_num` doesn't wrap in a segment.
    pub log2_max_frame_num: u8,
    /// `log2_max_pic_order_cnt_lsb_minus4 + 4`, chosen the same way.
    pub log2_max_poc_lsb: u8,
    /// The bytes kept for each picture's bitstream.
    pub coded_capacity: u32,
    /// Who writes the parameter sets and slice headers.
    pub headers: Headers,
    /// Whether the driver encodes through its low-power entrypoint (`VAEntrypointEncSliceLP`).
    pub low_power: bool,
    /// For H.265, whether inter pictures are low-delay B pictures (B slices whose list 1
    /// repeats list 0) rather than P pictures: where the driver wants both lists filled.
    pub low_delay_b: bool,
    /// The `VA_RC_*` mode asked of the driver: for H.265 always constant QP, each picture at the
    /// QP it is given.
    pub(crate) rate_control: u32,
    /// For H.265, the QP of the picture being sent: the constant one, or the one
    /// [`super::rate`] picked for it.
    pub(crate) slice_qp: u8,
    /// For H.265, the block sizes and tools the stream is coded with.
    pub(crate) tools: Tools,
}

/// The QP pictures under rate control have until one is picked: the middle.
const MIDDLE_QP: u8 = 26;

/// The most bytes an H.264 macroblock takes at 8 bits, with room for slice headers (as the
/// Vulkan encoder plans), and room for a picture's headers beyond them.
const MAX_MACROBLOCK_BYTES: u64 = 400;
const PICTURE_HEADROOM: u64 = 64 * 1024;

/// The widest and tallest picture H.264 allows (clause A.3.1), as the Vulkan encoder takes.
const MAX_SIZE: u32 = 1_055 * 16;

/// The packed headers Pieria writes: sequence, picture and slice headers.
const PACKED_ALL: u32 = packed::SEQUENCE | packed::PICTURE | packed::SLICE;

/// Plans `settings` in `codec` on a driver that answered `caps`. Pieria writes the headers
/// where the driver takes all three packed headers, unless `driver_headers` asks the driver to.
pub(crate) fn plan(
    settings: &Settings,
    codec: Codec,
    caps: &Caps,
    driver_headers: bool,
) -> Result<Plan, EncodeError> {
    check_settings(settings)?;
    let answered = |v: u32| (v != ATTRIB_NOT_SUPPORTED).then_some(v);
    if answered(caps.rt_formats).is_some_and(|f| f & codec.rt_format() == 0) {
        return Err(unsupported(
            "the driver doesn't encode 4:2:0 pictures at this bit depth",
        ));
    }
    let tools = if codec.is_hevc() {
        // The driver never controls H.265's rate, so it moves no QP within a picture.
        tools::choose(caps.hevc_features, caps.hevc_block_sizes, false)?
    } else {
        Tools::default()
    };
    // H.264 codes whole macroblocks, H.265 whole minimum coding blocks.
    let unit = if codec.is_hevc() {
        1 << tools.log2_min_cb
    } else {
        16
    };
    let coded_extent = coded_extent(settings, caps, unit)?;
    if answered(caps.max_ref_frames).is_some_and(|refs| refs & 0xffff == 0) {
        return Err(unsupported(
            "the driver can't keep a reference picture for P pictures",
        ));
    }
    let low_delay_b = check_prediction(caps.prediction_direction, codec)?;
    let (rate_control, max_bitrate) = rate_control(settings, codec, caps)?;
    let quality_levels = answered(caps.quality_range).unwrap_or(0).max(1);
    if settings.quality_level > quality_levels {
        return Err(unsupported(format!(
            "quality level {} is past the driver's {quality_levels}",
            settings.quality_level
        )));
    }
    let level_idc = if codec.is_hevc() {
        tools::level(coded_extent, settings.frame_rate, max_bitrate)?
    } else {
        level(coded_extent, settings.frame_rate, max_bitrate, u32::MAX)
            .map_err(|_| {
                unsupported("no H.264 level takes this picture size, frame rate and bitrate")
            })?
            .idc
    };
    // Each 16x16 block's worst case grows with the samples' bits: 10 for Main 10.
    let blocks = u64::from(coded_extent[0].div_ceil(16)) * u64::from(coded_extent[1].div_ceil(16));
    let bits = 8 + 2 * u64::from(codec.sample_bytes() - 1);
    let coded_capacity = u32::try_from(blocks * MAX_MACROBLOCK_BYTES * bits / 8 + PICTURE_HEADROOM)
        .map_err(|_| unsupported("a picture too large for one coded buffer"))?;
    let packed = answered(caps.packed_headers).unwrap_or(packed::NONE);
    let headers = headers(packed, rate_control, driver_headers);
    if codec.is_hevc() {
        check_hevc_headers(headers)?;
    }
    Ok(Plan {
        settings: *settings,
        codec,
        coded_extent,
        level_idc,
        max_bitrate,
        log2_max_frame_num: log2_at_least(u64::from(settings.gop)),
        log2_max_poc_lsb: log2_at_least(2 * u64::from(settings.gop)),
        coded_capacity,
        headers,
        low_power: caps.entrypoint == entrypoint::ENC_SLICE_LP,
        low_delay_b,
        rate_control,
        slice_qp: match settings.rate_control {
            RateControl::ConstantQp(qp) => qp,
            RateControl::Cbr(_) | RateControl::Vbr(_) => MIDDLE_QP,
        },
        tools,
    })
}

impl Plan {
    /// The `VA_ENC_PACKED_HEADER_*` bits the config is created with.
    pub(crate) fn packed_headers(&self) -> u32 {
        match self.headers {
            Headers::Pieria => PACKED_ALL,
            Headers::ParameterSets => packed::SEQUENCE | packed::PICTURE,
            Headers::Driver => packed::NONE,
        }
    }

    /// The most bytes a picture's bitstream may take.
    pub(crate) fn capacity(&self) -> usize {
        usize::try_from(self.coded_capacity).unwrap_or(usize::MAX)
    }

    /// The frame rate as libva's misc parameter takes it, the numerator in the low 16 bits and
    /// the denominator in the high 16, reduced; `None` where it doesn't fit.
    pub(crate) fn va_frame_rate(&self) -> Option<u32> {
        va_frame_rate(self.settings.frame_rate)
    }
}

/// The picture rounded up to whole units of `unit` samples, if the driver encodes pictures
/// that large.
fn coded_extent(settings: &Settings, caps: &Caps, unit: u32) -> Result<[u32; 2], EncodeError> {
    let coded = [
        settings.width.next_multiple_of(unit),
        settings.height.next_multiple_of(unit),
    ];
    let past = |size: u32, max: u32| max != ATTRIB_NOT_SUPPORTED && size > max;
    if past(coded[0], caps.max_width) || past(coded[1], caps.max_height) {
        return Err(unsupported(format!(
            "a {}x{} picture is larger than the driver encodes",
            coded[0], coded[1]
        )));
    }
    Ok(coded)
}

fn va_frame_rate([num, den]: [u32; 2]) -> Option<u32> {
    let (mut a, mut b) = (num, den);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let divisor = a.max(1);
    let (num, den) = (num / divisor, den / divisor);
    let fits = |v: u32| (1..=0xffff).contains(&v);
    (fits(num) && fits(den)).then_some(num | (den << 16))
}

/// Who writes the headers, given the packed headers the driver takes and the `VA_RC_*` mode.
/// At constant QP every slice's QP is the PPS's, so Pieria writes the slice headers too; under
/// rate control the driver picks each picture's QP, so it writes the slice headers itself and
/// Pieria only the parameter sets.
fn headers(packed: u32, rate_control: u32, driver_headers: bool) -> Headers {
    let sets = packed::SEQUENCE | packed::PICTURE;
    if driver_headers {
        Headers::Driver
    } else if rate_control == rc::CQP && packed & PACKED_ALL == PACKED_ALL {
        Headers::Pieria
    } else if rate_control != rc::CQP && packed & sets == sets {
        Headers::ParameterSets
    } else {
        Headers::Driver
    }
}

/// Refuses H.265 anywhere Pieria's own slice headers can't be used. libva's H.265 sequence
/// parameters carry neither the SPS's picture order count length nor its reference picture
/// sets, so slice headers a driver wrote couldn't be trusted to match Pieria's SPS.
fn check_hevc_headers(headers: Headers) -> Result<(), EncodeError> {
    if headers != Headers::Pieria {
        return Err(unsupported(
            "H.265 needs a driver that takes packed sequence, picture and slice headers",
        ));
    }
    Ok(())
}

/// Reads a driver's `VAConfigAttribPredictionDirection` answer: whether inter pictures must be
/// low-delay B pictures, or why the driver can't take pictures that refer to the one before.
/// A driver that can't predict from earlier pictures is refused. One that wants list 1 filled
/// too (`VA_PREDICTION_DIRECTION_BI_NOT_EMPTY`) gets H.265 B slices whose list 1 repeats list 0
/// (H.265 8.3.4 builds list 1 from the same set); for H.264 it is refused. No answer leaves
/// every direction open, and P pictures are sent.
fn check_prediction(direction: u32, codec: Codec) -> Result<bool, EncodeError> {
    if direction == ATTRIB_NOT_SUPPORTED {
        return Ok(false);
    }
    if direction & prediction::PREVIOUS == 0 {
        return Err(unsupported(
            "the driver doesn't predict from an earlier picture",
        ));
    }
    let both = direction & prediction::BI_NOT_EMPTY != 0;
    if both && !codec.is_hevc() {
        return Err(unsupported(
            "the driver wants both reference lists filled, and Pieria's P pictures use one",
        ));
    }
    Ok(both)
}

/// Refuses settings no encoder could take.
fn check_settings(s: &Settings) -> Result<(), EncodeError> {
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
        RateControl::ConstantQp(qp) if qp > 51 => {
            Err(EncodeError::Invalid("the QP runs from 0 to 51"))
        }
        RateControl::Cbr(0) | RateControl::Vbr(0) => {
            Err(EncodeError::Invalid("the bitrate must be more than zero"))
        }
        _ => Ok(()),
    }
}

/// The `VA_RC_*` mode and peak bitrate for `settings`, or why the driver can't do them. H.265's
/// mode is always constant QP: under the driver's rate control it picks each picture's QP, which a
/// slice header Pieria wrote ahead of time can't carry, while libva has no way for a driver to say
/// it rewrites one. So Pieria picks the QPs itself ([`super::rate`]).
fn rate_control(settings: &Settings, codec: Codec, caps: &Caps) -> Result<(u32, u64), EncodeError> {
    let rc = settings.rate_control;
    let (mode, name) = match rc {
        _ if codec.is_hevc() => (rc::CQP, "constant-qp"),
        RateControl::ConstantQp(_) => (rc::CQP, rc.name()),
        RateControl::Cbr(_) => (rc::CBR, rc.name()),
        RateControl::Vbr(_) => (rc::VBR, rc.name()),
    };
    let offered = caps.rate_control != ATTRIB_NOT_SUPPORTED && caps.rate_control & mode != 0;
    if !offered {
        return Err(unsupported(format!(
            "the driver doesn't offer {name} rate control"
        )));
    }
    let peak = match rc {
        RateControl::ConstantQp(_) => return Ok((mode, 0)),
        RateControl::Cbr(bitrate) => bitrate,
        RateControl::Vbr(bitrate) => bitrate.saturating_mul(2),
    };
    if codec.is_hevc() {
        return Ok((mode, peak));
    }
    if peak > u64::from(u32::MAX) {
        return Err(unsupported(format!(
            "a peak of {peak} bit/s is past what libva takes"
        )));
    }
    if va_frame_rate(settings.frame_rate).is_none() {
        return Err(unsupported(
            "rate control needs a frame rate whose reduced terms fit 16 bits",
        ));
    }
    Ok((mode, peak))
}

#[cfg(test)]
mod tests;
