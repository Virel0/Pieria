//! AV1 for the Vulkan encoder, as plain values: what a driver answers about its AV1 encoder
//! ([`Av1Caps`]), the levels of the AV1 specification's annex A, the tools a plan uses, and the
//! sequence header Pieria asks for. [`frame`] plans each frame and checks it before anything is
//! recorded; [`units`] checks what the driver wrote. Nothing here calls Vulkan.
//!
//! The stream is a key frame, then frames each predicted from that key frame alone ([`frame`]),
//! a segment at a time (`docs/decisions/gpu-encode-segments.md`). Pieria writes the temporal delimiters
//! and, before each key frame, the sequence header the driver encoded; the driver writes each
//! frame's own OBUs (the Vulkan specification's "AV1 Encode Bitstream Data Access").

pub mod frame;
pub mod level;
pub mod units;

use pieria_headers::av1::{ColorConfig, OperatingPoint, SequenceHeader};

use super::{Codec, EncodeError, Plan, unsupported};

pub use frame::{Av1Frame, check_frame, frame};
pub use level::{LEVELS, LevelLimits, default_bitrate, level};
pub use units::{Units, check_sequence_header};

/// `VK_VIDEO_ENCODE_AV1_SUPERBLOCK_SIZE_64_BIT_KHR` and `..._128_BIT_KHR`.
pub const SUPERBLOCK_64: u32 = 0x1;
/// See [`SUPERBLOCK_64`].
pub const SUPERBLOCK_128: u32 = 0x2;

/// `OrderHintBits`: order hints of 8 bits, AV1's most, so frames up to 127 apart are ordered.
pub const ORDER_HINT_BITS: u8 = 8;

/// The most frames a segment holds: every frame reads its segment's key frame, which must be
/// at most 127 frames before it, as `get_relative_dist` puts a frame 128 or more after it into
/// the future with 8-bit order hints.
pub const MOST_FRAMES: u32 = 1 << (ORDER_HINT_BITS - 1);

/// `seq_force_integer_mv`'s and `seq_force_screen_content_tools`' `SELECT_*` value: the frame
/// header says.
const SELECT: u8 = 2;

/// What a device's driver answered about AV1 encoding beyond [`super::EncoderCaps`]:
/// `VkVideoEncodeAV1CapabilitiesKHR`'s members Pieria uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Av1Caps {
    /// `codedPictureAlignment`: the driver enlarges frames whose size, rounded up to 8, isn't
    /// a multiple of it.
    pub coded_picture_alignment: [u32; 2],
    /// `superblockSizes`: [`SUPERBLOCK_64`], [`SUPERBLOCK_128`].
    pub superblock_sizes: u32,
    /// `maxSingleReferenceCount`.
    pub max_single_reference_count: u32,
    /// `singleReferenceNameMask`: bit i for the reference name `LAST_FRAME + i`.
    pub single_reference_name_mask: u32,
    /// `minQIndex`.
    pub min_q_index: u32,
    /// `maxQIndex`.
    pub max_q_index: u32,
}

/// What a plan uses of AV1, from what the driver answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tools {
    /// Superblocks of 128 x 128 samples rather than 64 x 64: only where the driver has no 64.
    pub use_128x128_superblock: bool,
    /// What the driver answered, which every frame is checked against.
    pub caps: Av1Caps,
}

/// The tools a plan uses, or why the driver's answer can't be planned for: it must offer a
/// superblock size, predict from `LAST_FRAME` alone, and give quantizer indexes within AV1's.
pub fn tools(caps: &Av1Caps) -> Result<Tools, EncodeError> {
    let use_128x128_superblock = match caps.superblock_sizes & (SUPERBLOCK_64 | SUPERBLOCK_128) {
        0 => return Err(no("the device offers no AV1 superblock size")),
        SUPERBLOCK_128 => true,
        _ => false,
    };
    if caps.max_single_reference_count < 1 || caps.single_reference_name_mask & 1 == 0 {
        return Err(no(
            "the device can't predict an AV1 frame from the one before",
        ));
    }
    if caps.min_q_index > caps.max_q_index || caps.max_q_index > 255 {
        return Err(no(
            "the device's AV1 quantizer range isn't one Pieria takes",
        ));
    }
    Ok(Tools {
        use_128x128_superblock,
        caps: *caps,
    })
}

/// Refuses a picture whose frames the driver would enlarge: AV1 codes any size, but a driver
/// whose `codedPictureAlignment` isn't 8 x 8 enlarges a frame whose size, rounded up to 8,
/// isn't a multiple of it, and a stream of frames larger than the pictures isn't what was
/// asked. An alignment that isn't a power of two from 8 to 64 is refused as untrustworthy.
pub fn check_alignment(size: [u32; 2], caps: &Av1Caps) -> Result<(), EncodeError> {
    for (side, align) in size.into_iter().zip(caps.coded_picture_alignment) {
        let align = align.max(8);
        if align > 64 || !align.is_power_of_two() {
            return Err(no(
                "the device's AV1 picture alignment isn't one Pieria takes",
            ));
        }
        if !side.next_multiple_of(8).is_multiple_of(align) {
            return Err(unsupported(format!(
                "the device codes AV1 frames only in multiples of {align} samples: \
                 a {}x{} picture would be enlarged",
                size[0], size[1]
            )));
        }
    }
    Ok(())
}

/// The sequence header Pieria asks the driver to encode for `plan`: Main profile, 4:2:0 at the
/// codec's depth, colours unspecified, frames of the planned size alone (no size changes), 8-bit
/// order hints, no frame IDs, film grain, superres or timing information, one operating point
/// at the planned level, Main tier. Tools a driver may choose per frame are
/// offered (filter intra, the intra edge filter, motion vectors from references, CDEF, loop
/// restoration); the driver may turn any off, and the stream is read as it encoded it.
pub fn sequence_header(plan: &Plan) -> SequenceHeader {
    let [width, height] = plan.picture_extent();
    let ten_bit = plan.codec.ten_bit();
    let bits_minus_1 =
        |side: u32| u8::try_from(31 - side.saturating_sub(1).max(1).leading_zeros()).unwrap_or(15);
    SequenceHeader {
        seq_profile: 0,
        still_picture: false,
        reduced_still_picture_header: false,
        // The containers' timestamps rule (AV1 in ISOBMFF and in Matroska both say the flag
        // SHOULD be 0).
        timing_info: None,
        decoder_model_info: None,
        initial_display_delay_present: false,
        operating_points: vec![OperatingPoint {
            operating_point_idc: 0,
            seq_level_idx: plan.level.idc,
            seq_tier: 0,
            operating_parameters_info: None,
            initial_display_delay_minus_1: None,
        }],
        frame_width_bits_minus_1: bits_minus_1(width),
        frame_height_bits_minus_1: bits_minus_1(height),
        max_frame_width_minus_1: u16::try_from(width.saturating_sub(1)).unwrap_or(u16::MAX),
        max_frame_height_minus_1: u16::try_from(height.saturating_sub(1)).unwrap_or(u16::MAX),
        frame_id_numbers_present: false,
        delta_frame_id_length_minus_2: 0,
        additional_frame_id_length_minus_1: 0,
        use_128x128_superblock: plan.av1.is_some_and(|t| t.use_128x128_superblock),
        enable_filter_intra: true,
        enable_intra_edge_filter: true,
        enable_interintra_compound: false,
        enable_masked_compound: false,
        enable_warped_motion: false,
        enable_dual_filter: false,
        enable_order_hint: true,
        enable_jnt_comp: false,
        enable_ref_frame_mvs: true,
        seq_choose_screen_content_tools: false,
        seq_force_screen_content_tools: 0,
        // Not coded with screen content tools off: integer motion vectors are the frame's to
        // choose, as a reader infers them.
        seq_choose_integer_mv: true,
        seq_force_integer_mv: SELECT,
        order_hint_bits_minus_1: ORDER_HINT_BITS - 1,
        enable_superres: false,
        enable_cdef: true,
        enable_restoration: true,
        color_config: ColorConfig {
            high_bitdepth: ten_bit,
            twelve_bit: false,
            mono_chrome: false,
            color_description_present: false,
            color_primaries: 2,
            transfer_characteristics: 2,
            matrix_coefficients: 2,
            color_range: false,
            subsampling_x: true,
            subsampling_y: true,
            chroma_sample_position: 0,
            separate_uv_delta_q: false,
        },
        film_grain_params_present: false,
    }
}

/// Whether `codec` is AV1.
pub fn is_av1(codec: Codec) -> bool {
    matches!(codec, Codec::Av1 | Codec::Av1_10)
}

fn no(why: &str) -> EncodeError {
    unsupported(why.to_owned())
}

#[cfg(test)]
mod tests;
