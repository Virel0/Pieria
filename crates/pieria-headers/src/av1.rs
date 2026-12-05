//! AV1: OBUs in the low overhead bitstream format, sequence headers with their colour
//! configuration (AV1 Bitstream & Decoding Process Specification, v1.0.0 with errata 1, 5.3, 5.5
//! and 6.4), and the configuration record MP4 and Matroska carry (AV1 Codec ISO Media File Format
//! Binding, v1.3.0, 2.3).

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::{Colour, byte, invalid, small};

/// The OBU type of a sequence header (6.2.2).
pub const OBU_SEQUENCE_HEADER: u8 = 1;

/// One open bitstream unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Obu<'a> {
    /// Its type: 1 sequence header, 2 temporal delimiter, 5 metadata, 6 frame…
    pub obu_type: u8,
    /// Its temporal layer, 0 without an extension header.
    pub temporal_id: u8,
    /// Its spatial layer, 0 without an extension header.
    pub spatial_id: u8,
    /// What follows its header and size.
    pub payload: &'a [u8],
}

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

/// Splits `data` into OBUs (5.3.1). An OBU without a size runs to the end of `data`.
pub fn obus(data: &[u8]) -> Result<Vec<Obu<'_>>, Error> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rest) = data.get(pos..).filter(|r| !r.is_empty()) {
        let at = offset(pos);
        let (&header, mut tail) = rest.split_first().ok_or(Error::Truncated { at })?;
        if header & 0x80 != 0 {
            return Err(Error::Invalid {
                at,
                what: "an OBU with its forbidden bit set",
            });
        }
        let (mut temporal_id, mut spatial_id) = (0, 0);
        if header & 0x04 != 0 {
            let (&extension, after) = tail.split_first().ok_or(Error::Truncated { at })?;
            (temporal_id, spatial_id, tail) = (extension >> 5, (extension >> 3) & 0x03, after);
        }
        let payload = if header & 0x02 != 0 {
            let (size, after) = leb128(tail).ok_or(Error::Invalid {
                at,
                what: "an OBU size that isn't a valid leb128",
            })?;
            tail = after;
            let size = usize::try_from(size).map_err(|_| Error::Truncated { at })?;
            tail.get(..size).ok_or(Error::Truncated { at })?
        } else {
            tail
        };
        out.push(Obu {
            obu_type: (header >> 3) & 0x0F,
            temporal_id,
            spatial_id,
            payload,
        });
        let used = rest.len() - tail.len() + payload.len();
        pos = pos.saturating_add(used);
    }
    Ok(out)
}

/// The first sequence header among the OBUs in `data`, if there is one.
pub fn find_sequence_header(data: &[u8]) -> Result<Option<Av1SequenceHeader>, Error> {
    obus(data)?
        .iter()
        .find(|o| o.obu_type == OBU_SEQUENCE_HEADER)
        .map(|o| parse_sequence_header(o.payload))
        .transpose()
}

/// Reads a sequence header OBU's payload (5.5).
pub fn parse_sequence_header(payload: &[u8]) -> Result<Av1SequenceHeader, Error> {
    let mut r = BitReader::new(payload);
    let profile = bits(&mut r, 3)?;
    if profile > 2 {
        return Err(Error::Unsupported {
            at: 0,
            what: "an AV1 profile the specification reserves",
        });
    }
    let still_picture = r.read_bit()?;
    let reduced = r.read_bit()?;
    let points = if reduced {
        Points {
            level: bits(&mut r, 5)?,
            tier: 0,
            timing: None,
        }
    } else {
        operating_points(&mut r)?
    };
    let width_bits = bits(&mut r, 4)?.saturating_add(1);
    let height_bits = bits(&mut r, 4)?.saturating_add(1);
    let width = small(r.read_bits(width_bits.into())?)?.saturating_add(1);
    let height = small(r.read_bits(height_bits.into())?)?.saturating_add(1);
    coding_tools(&mut r, reduced)?;
    let c = color_config(&mut r, profile)?;
    let film_grain = r.read_bit()?;
    Ok(Av1SequenceHeader {
        profile,
        still_picture,
        reduced_still_picture_header: reduced,
        level: points.level,
        tier: points.tier,
        width,
        height,
        bit_depth: c.bit_depth,
        monochrome: c.monochrome,
        subsampling_x: c.subsampling_x,
        subsampling_y: c.subsampling_y,
        chroma_sample_position: c.chroma_sample_position,
        colour: c.colour,
        timing: points.timing,
        film_grain,
    })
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

/// A little-endian base-128 number of up to eight bytes, and what follows it (4.10.5). Values
/// above 32 bits break bitstream conformance and are refused.
fn leb128(data: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    for (i, &b) in data.iter().take(8).enumerate() {
        value |= u64::from(b & 0x7F) << (7 * i);
        if b & 0x80 == 0 {
            let rest = data.get(i + 1..)?;
            return (value <= u64::from(u32::MAX)).then_some((value, rest));
        }
    }
    None
}

/// The first operating point's level and tier, and the timing, if given.
struct Points {
    level: u8,
    tier: u8,
    timing: Option<(u32, u32)>,
}

/// Reads the timing and operating points of a full sequence header.
fn operating_points(r: &mut BitReader<'_>) -> Result<Points, Error> {
    let mut timing = None;
    let mut buffer_delay_bits = None;
    if r.read_bit()? {
        let num_units = small(r.read_bits(32)?)?;
        let time_scale = small(r.read_bits(32)?)?;
        timing = Some((num_units, time_scale));
        if r.read_bit()? {
            skip_uvlc(r)?; // num_ticks_per_picture_minus_1
        }
        if r.read_bit()? {
            // decoder_model_info
            buffer_delay_bits = Some(bits(r, 5)?.saturating_add(1));
            r.skip_bits(32 + 5 + 5)?;
        }
    }
    let initial_display_delay = r.read_bit()?;
    let count = bits(r, 5)?.saturating_add(1);
    let mut first = None;
    for _ in 0..count {
        r.skip_bits(12)?; // operating_point_idc
        let level = bits(r, 5)?;
        let tier = if level > 7 {
            u8::from(r.read_bit()?)
        } else {
            0
        };
        first.get_or_insert((level, tier));
        if let Some(n) = buffer_delay_bits
            && r.read_bit()?
        {
            r.skip_bits(2 * u64::from(n) + 1)?; // operating_parameters_info
        }
        if initial_display_delay && r.read_bit()? {
            r.skip_bits(4)?;
        }
    }
    let (level, tier) = first.unwrap_or_default();
    Ok(Points {
        level,
        tier,
        timing,
    })
}

/// Steps over the coding tool flags between the frame size and the colour configuration.
fn coding_tools(r: &mut BitReader<'_>, reduced: bool) -> Result<(), Error> {
    if !reduced && r.read_bit()? {
        r.skip_bits(4 + 3)?; // frame ID lengths
    }
    r.skip_bits(3)?; // 128x128 superblocks, filter intra, intra edge filter
    if !reduced {
        inter_tools(r)?;
    }
    r.skip_bits(3) // superres, CDEF, loop restoration
}

/// Steps over the tools for prediction between frames, which a reduced header leaves out.
fn inter_tools(r: &mut BitReader<'_>) -> Result<(), Error> {
    r.skip_bits(4)?; // interintra, masked compound, warped motion, dual filter
    let order_hint = r.read_bit()?;
    if order_hint {
        r.skip_bits(2)?; // jnt_comp, ref_frame_mvs
    }
    let screen_content = if r.read_bit()? {
        2 // SELECT_SCREEN_CONTENT_TOOLS
    } else {
        u8::from(r.read_bit()?)
    };
    if screen_content > 0 && !r.read_bit()? {
        r.skip_bits(1)?; // seq_force_integer_mv
    }
    if order_hint {
        r.skip_bits(3)?; // order_hint_bits_minus_1
    }
    Ok(())
}

/// What `color_config` gives.
struct ColorConfig {
    bit_depth: u8,
    monochrome: bool,
    subsampling_x: bool,
    subsampling_y: bool,
    chroma_sample_position: u8,
    colour: Colour,
}

/// Reads `color_config` (5.5.2).
fn color_config(r: &mut BitReader<'_>, profile: u8) -> Result<ColorConfig, Error> {
    let high_bitdepth = r.read_bit()?;
    let bit_depth = match (
        high_bitdepth,
        profile == 2 && high_bitdepth && r.read_bit()?,
    ) {
        (_, true) => 12,
        (true, false) => 10,
        (false, false) => 8,
    };
    let monochrome = profile != 1 && r.read_bit()?;
    let (primaries, transfer, matrix) = if r.read_bit()? {
        (byte(r)?, byte(r)?, byte(r)?)
    } else {
        (2, 2, 2)
    };
    let mut c = ColorConfig {
        bit_depth,
        monochrome,
        subsampling_x: true,
        subsampling_y: true,
        chroma_sample_position: 0,
        colour: Colour {
            primaries,
            transfer,
            matrix,
            full_range: true,
        },
    };
    if monochrome {
        c.colour.full_range = r.read_bit()?;
        return Ok(c);
    }
    // BT.709 primaries, sRGB transfer and the identity matrix: full-range 4:4:4.
    if (primaries, transfer, matrix) == (1, 13, 0) {
        (c.subsampling_x, c.subsampling_y) = (false, false);
    } else {
        c.colour.full_range = r.read_bit()?;
        (c.subsampling_x, c.subsampling_y) = match (profile, bit_depth) {
            (0, _) => (true, true),
            (1, _) => (false, false),
            (_, 12) => {
                let x = r.read_bit()?;
                (x, x && r.read_bit()?)
            }
            _ => (true, false),
        };
        if c.subsampling_x && c.subsampling_y {
            c.chroma_sample_position = bits(r, 2)?;
        }
    }
    r.skip_bits(1)?; // separate_uv_delta_q
    Ok(c)
}

/// Steps over a `uvlc()` value (4.10.3).
fn skip_uvlc(r: &mut BitReader<'_>) -> Result<(), Error> {
    let mut leading_zeros = 0u64;
    while !r.read_bit()? {
        leading_zeros += 1;
    }
    if leading_zeros < 32 {
        r.skip_bits(leading_zeros)?;
    }
    Ok(())
}

/// A field of at most eight bits.
fn bits(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    u8::try_from(r.read_bits(n)?).map_err(|_| invalid("a field wider than it can be"))
}

fn offset(pos: usize) -> u64 {
    u64::try_from(pos).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
