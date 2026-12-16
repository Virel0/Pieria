//! AV1 (AV1 Bitstream & Decoding Process Specification, v1.0.0 with errata 1): OBUs in the low
//! overhead bitstream format and the length delimited one of annex B, temporal units and
//! operating points (5.3, 6.2 and 7.5); sequence headers in full (5.5 and 6.4), and what a
//! probe reports of them; frame headers in full and the reference slots (5.9, 6.8, 7.20 and
//! 7.21); tile groups, and a stream read a temporal unit at a time for a GPU decoder (5.11.1,
//! 7.4 and 7.18); and the configuration record MP4 and Matroska carry (AV1 Codec ISO Media File
//! Format Binding, v1.3.0, 2.3).

use pieria_core::Error;

use crate::Colour;

mod bits;
mod frame;
mod obu;
mod refs;
mod sequence;
mod stream;
mod tile_group;

use bits::Ranges;
pub use frame::{
    Cdef, FilmGrain, FrameHeader, FrameSize, FrameType, GlobalMotion, LoopFilter, LoopRestoration,
    PRIMARY_REF_NONE, Quantization, Segmentation, TileInfo, parse_frame_header,
};
#[cfg(test)]
use obu::leb128;
pub use obu::{Obu, annex_b, kind, obus, obus_within, temporal_units};

/// A metadata OBU's `metadata_type` (5.8.1) and what follows it.
pub(crate) fn metadata_type(payload: &[u8]) -> Option<(u64, &[u8])> {
    obu::leb128(payload)
}
pub use refs::{NUM_REF_FRAMES, REFS_PER_FRAME, RefFrame, Refs, TOTAL_REFS_PER_FRAME};
pub use sequence::{
    ColorConfig, DecoderModelInfo, OperatingParameters, OperatingPoint, SELECT, SequenceHeader,
    TimingInfo,
};
pub use stream::{Decode, Frame, MOST_SLOTS, Shown, Stream};
pub use tile_group::{Tile, TileGroup, parse_tile_group};

/// The OBU type of a sequence header (6.2.2).
pub const OBU_SEQUENCE_HEADER: u8 = kind::SEQUENCE_HEADER;

/// What an AV1 sequence header says about the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Av1SequenceHeader {
    /// 0 Main, 1 High, 2 Professional.
    pub profile: u8,
    /// Whether the stream is one picture.
    pub still_picture: bool,
    /// Whether the header is the short form only still pictures use.
    pub reduced_still_picture_header: bool,
    /// The first operating point's level, as `seq_level_idx`: 8 is level 4.0, 12 is 5.0.
    pub level: u8,
    /// The first operating point's tier: 0 Main, 1 High.
    pub tier: u8,
    /// The largest frame width.
    pub width: u32,
    /// The largest frame height.
    pub height: u32,
    /// Bits per sample: 8, 10 or 12.
    pub bit_depth: u8,
    /// Whether there is only luma.
    pub monochrome: bool,
    /// Whether chroma is halved across.
    pub subsampling_x: bool,
    /// Whether chroma is halved down.
    pub subsampling_y: bool,
    /// Where 4:2:0 chroma sits: 0 unknown, 1 vertical, 2 colocated.
    pub chroma_sample_position: u8,
    /// Colour description and range; 2 means unspecified, as in H.273.
    pub colour: Colour,
    /// `num_units_in_display_tick` and `time_scale`, if the header gives them.
    pub timing: Option<(u32, u32)>,
    /// Whether frames may carry film grain parameters.
    pub film_grain: bool,
}

/// What an AV1 configuration record (`av1C`, or Matroska's `CodecPrivate`) holds. Its fields
/// repeat the sequence header's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Av1Config {
    /// As in the sequence header.
    pub profile: u8,
    /// The first operating point's level, as in the sequence header.
    pub level: u8,
    /// The first operating point's tier, as in the sequence header.
    pub tier: u8,
    /// Whether samples have more than 8 bits.
    pub high_bitdepth: bool,
    /// Whether samples have 12 bits.
    pub twelve_bit: bool,
    /// As in the sequence header.
    pub monochrome: bool,
    /// As in the sequence header.
    pub subsampling_x: bool,
    /// As in the sequence header.
    pub subsampling_y: bool,
    /// As in the sequence header.
    pub chroma_sample_position: u8,
    /// How many samples to decode before presenting the first, if the record says.
    pub initial_presentation_delay: Option<u8>,
    /// OBUs that apply to every sample, a sequence header first if there is one.
    pub config_obus: Vec<u8>,
}

/// The first sequence header among the OBUs in `data`, if there is one.
pub fn find_sequence_header(data: &[u8]) -> Result<Option<Av1SequenceHeader>, Error> {
    obus(data)?
        .iter()
        .find(|o| o.obu_type == OBU_SEQUENCE_HEADER)
        .map(|o| parse_sequence_header(o.payload))
        .transpose()
}

/// Reads a sequence header OBU's payload (5.5) for what a probe reports. Unlike
/// [`parse_sequence`], it keeps values outside the ranges 6.4 gives them, which a decoder would
/// refuse but which still leave the picture's size, profile and colours to report.
pub fn parse_sequence_header(payload: &[u8]) -> Result<Av1SequenceHeader, Error> {
    let s = sequence::read(payload, Ranges::Unchecked)?;
    let first = s.operating_points.first().copied();
    let c = s.color_config;
    Ok(Av1SequenceHeader {
        profile: s.seq_profile,
        still_picture: s.still_picture,
        reduced_still_picture_header: s.reduced_still_picture_header,
        level: first.map_or(0, |p| p.seq_level_idx),
        tier: first.map_or(0, |p| p.seq_tier),
        width: u32::from(s.max_frame_width_minus_1) + 1,
        height: u32::from(s.max_frame_height_minus_1) + 1,
        bit_depth: c.bit_depth(),
        monochrome: c.mono_chrome,
        subsampling_x: c.subsampling_x,
        subsampling_y: c.subsampling_y,
        chroma_sample_position: c.chroma_sample_position,
        colour: Colour {
            primaries: c.color_primaries,
            transfer: c.transfer_characteristics,
            matrix: c.matrix_coefficients,
            full_range: c.color_range,
        },
        timing: s
            .timing_info
            .map(|t| (t.num_units_in_display_tick, t.time_scale)),
        film_grain: s.film_grain_params_present,
    })
}

/// Reads a sequence header OBU's payload (5.5) in full, as a decoder needs it, refusing values
/// outside the ranges 6.4 gives them: a reserved profile or level, a reduced still picture
/// header for more than one picture, zero ticks, two operating points with the same layers,
/// and the identity matrix with subsampled chroma.
pub fn parse_sequence(payload: &[u8]) -> Result<SequenceHeader, Error> {
    sequence::read(payload, Ranges::Checked)
}

/// Reads an AV1 configuration record (AV1 Codec ISO Media File Format Binding, 2.3.3).
pub fn parse_av1_config(data: &[u8]) -> Result<Av1Config, Error> {
    let (head, config_obus) = data
        .split_first_chunk::<4>()
        .ok_or(Error::Truncated { at: 0 })?;
    let [first, second, third, fourth] = *head;
    if first != 0x81 {
        return Err(Error::Unsupported {
            at: 0,
            what: "an AV1 configuration record other than version 1",
        });
    }
    Ok(Av1Config {
        profile: second >> 5,
        level: second & 0x1F,
        tier: third >> 7,
        high_bitdepth: third & 0x40 != 0,
        twelve_bit: third & 0x20 != 0,
        monochrome: third & 0x10 != 0,
        subsampling_x: third & 0x08 != 0,
        subsampling_y: third & 0x04 != 0,
        chroma_sample_position: third & 0x03,
        initial_presentation_delay: (fourth & 0x10 != 0).then_some((fourth & 0x0F) + 1),
        config_obus: config_obus.to_vec(),
    })
}

/// Writes an AV1 configuration record (AV1 Codec ISO Media File Format Binding, 2.3.3; Matroska's
/// `CodecPrivate` for `V_AV1` is the same) around `sequence_header`, one sequence header OBU
/// with its size field, as `configOBUs`: version 1, the header's profile, first operating
/// point's level and tier, bit depth, chroma format and sample position, and no initial
/// presentation delay. Anything else, or a header that doesn't read, is refused.
pub fn write_av1_config(sequence_header: &[u8]) -> Result<Vec<u8>, Error> {
    let refused = Error::Invalid {
        at: 0,
        what: "an AV1 configuration record needs one sequence header OBU with its size",
    };
    let units = obus(sequence_header)?;
    let [obu] = units.as_slice() else {
        return Err(refused);
    };
    let sized = sequence_header.first().is_some_and(|b| b & 0x02 != 0);
    if obu.obu_type != OBU_SEQUENCE_HEADER || !sized {
        return Err(refused);
    }
    let s = parse_sequence(obu.payload)?;
    let first = s.operating_points.first().copied();
    let c = s.color_config;
    let level = first.map_or(0, |p| p.seq_level_idx) & 0x1F;
    let flags = [
        first.is_some_and(|p| p.seq_tier == 1),
        c.high_bitdepth,
        c.twelve_bit,
        c.mono_chrome,
        c.subsampling_x,
        c.subsampling_y,
    ]
    .iter()
    .fold(0u8, |byte, &f| (byte << 1) | u8::from(f));
    let mut out = vec![
        0x81,
        ((s.seq_profile & 0x07) << 5) | level,
        (flags << 2) | (c.chroma_sample_position & 0x03),
        0,
    ];
    out.extend_from_slice(sequence_header);
    Ok(out)
}

#[cfg(test)]
mod tests;
