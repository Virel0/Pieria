//! DTS-UHD, the format of DTS:X in streaming and downloads (ETSI TS 103 491 v1.2.1): MP4's `udts`
//! box (B.2.2.3), the transport stream descriptor (C.2.2), and a frame's table of contents with
//! the stream parameters of a sync frame (6.4.3 to 6.4.6).
//!
//! DTS:X on Blu-ray is carried differently, inside a DTS-HD stream ([`crate::dts_hd`]), and isn't
//! in the specification.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::dts::{byte, small};
use crate::invalid;

/// The sync word of a sync frame, where decoding can start.
pub const SYNC: u32 = 0x4041_1BF2;

/// The sync word of other frames.
pub const NON_SYNC: u32 = 0x71C4_42E8;

/// The transport stream descriptor's tag, and the extension tag after it.
pub const TS_DESCRIPTOR_TAG: (u8, u8) = (0x7F, 0x21);

/// The speakers of `ChannelMask` (table B-5), one bit each.
pub mod channel {
    /// Centre.
    pub const C: u32 = 1 << 0;
    /// Left.
    pub const L: u32 = 1 << 1;
    /// Right.
    pub const R: u32 = 1 << 2;
    /// Left surround.
    pub const LS: u32 = 1 << 3;
    /// Right surround.
    pub const RS: u32 = 1 << 4;
    /// Low-frequency effects.
    pub const LFE1: u32 = 1 << 5;
    /// Centre surround.
    pub const CS: u32 = 1 << 6;
    /// Left rear surround.
    pub const LSR: u32 = 1 << 7;
    /// Right rear surround.
    pub const RSR: u32 = 1 << 8;
    /// Left side surround.
    pub const LSS: u32 = 1 << 9;
    /// Right side surround.
    pub const RSS: u32 = 1 << 10;
    /// Left centre.
    pub const LC: u32 = 1 << 11;
    /// Right centre.
    pub const RC: u32 = 1 << 12;
    /// Left height.
    pub const LH: u32 = 1 << 13;
    /// Centre height.
    pub const CH: u32 = 1 << 14;
    /// Right height.
    pub const RH: u32 = 1 << 15;
    /// A second low-frequency effects channel.
    pub const LFE2: u32 = 1 << 16;
    /// Left wide.
    pub const LW: u32 = 1 << 17;
    /// Right wide.
    pub const RW: u32 = 1 << 18;
    /// Overhead, top centre surround.
    pub const OH: u32 = 1 << 19;
    /// Left height side.
    pub const LHS: u32 = 1 << 20;
    /// Right height side.
    pub const RHS: u32 = 1 << 21;
    /// Centre height rear.
    pub const CHR: u32 = 1 << 22;
    /// Left height rear.
    pub const LHR: u32 = 1 << 23;
    /// Right height rear.
    pub const RHR: u32 = 1 << 24;
    /// Centre low front.
    pub const CB: u32 = 1 << 25;
    /// Left low front.
    pub const LB: u32 = 1 << 26;
    /// Right low front.
    pub const RB: u32 = 1 << 27;
    /// Left top front.
    pub const LTF: u32 = 1 << 28;
    /// Right top front.
    pub const RTF: u32 = 1 << 29;
    /// Left top rear.
    pub const LTR: u32 = 1 << 30;
    /// Right top rear.
    pub const RTR: u32 = 1 << 31;
}

/// What the default presentation is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsUhdLayout {
    /// Audio presentations in the stream, 1 to 32.
    pub presentations: u8,
    /// The default presentation's speakers, as a [`channel`] mask; 0 for objects, ambisonics or
    /// other representations without one.
    pub channel_mask: u32,
    /// Samples per second.
    pub sample_rate: u32,
    /// 0 channels, 1 and 2 channels rendered from richer 2D or 3D content, 3 binaural,
    /// 4 ambisonics, 5 tracks with a mixing matrix, 6 3D objects, 7 a combination (table B-8).
    pub representation_type: u8,
}

/// What a `udts` box or the transport stream descriptor says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsUhdConfig {
    /// The decoder profile the stream needs: 2 for `dtsx`, 3 for `dtsy`.
    pub decoder_profile: u8,
    /// Samples per frame at the base sample rate: 512, 1024, 2048 or 4096.
    pub frame_duration: u32,
    /// The most bytes a frame's payload takes, if the code isn't reserved.
    pub max_payload: Option<u32>,
    /// 0 for the main stream, 1 to 7 for auxiliary ones.
    pub stream_index: u8,
    /// The default presentation's layout. The descriptor's short form leaves it out.
    pub layout: Option<DtsUhdLayout>,
}

/// What a frame's table of contents says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsUhdFrame {
    /// Whether it's a sync frame.
    pub sync: bool,
    /// The table of contents' size in bytes, from the sync word through its CRC.
    pub toc_size: u32,
    /// The stream parameters, which only sync frames carry.
    pub stream: Option<DtsUhdStream>,
}

/// The stream parameters of a sync frame (6.4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsUhdStream {
    /// Whether the content is a plain channel mix, without objects.
    pub channel_mix_only: bool,
    /// The stream's version, major and minor.
    pub version: (u32, u32),
    /// The frame's duration in clock periods.
    pub frame_duration: u32,
    /// The clock rate in Hz: 32000, 44100 or 48000.
    pub clock_rate: u32,
    /// Samples per second.
    pub sample_rate: u32,
}

impl DtsUhdStream {
    /// Samples per channel in the frame's duration.
    pub fn samples(&self) -> u32 {
        self.frame_duration * (self.sample_rate / self.clock_rate.max(1))
    }
}

/// Reads a `udts` box's body (table B-2).
pub fn parse_udts(data: &[u8]) -> Result<DtsUhdConfig, Error> {
    let mut r = BitReader::new(data);
    let decoder_profile = byte(&mut r, 6)? + 2;
    let frame_duration = 512 << r.read_bits(2)?;
    let max_payload = max_payload(byte(&mut r, 3)?);
    let presentations = byte(&mut r, 5)? + 1;
    let layout = layout(&mut r, presentations)?;
    let stream_index = byte(&mut r, 3)?;
    r.skip_bits(1)?; // ExpansionBoxPresent
    r.skip_bits(u64::from(presentations))?; // IDTagPresent flags
    Ok(DtsUhdConfig {
        decoder_profile,
        frame_duration: u32::try_from(frame_duration).unwrap_or(0),
        max_payload,
        stream_index,
        layout: Some(layout),
    })
}

/// Reads the transport stream descriptor's body: what follows its tag and length, starting with
/// the extension tag (table C-1).
pub fn parse_ts_descriptor(data: &[u8]) -> Result<DtsUhdConfig, Error> {
    let mut r = BitReader::new(data);
    if byte(&mut r, 8)? != TS_DESCRIPTOR_TAG.1 {
        return Err(invalid("a descriptor that isn't DTS-UHD's"));
    }
    let decoder_profile = byte(&mut r, 6)? + 2;
    let frame_duration = 512 << r.read_bits(2)?;
    let max_payload = max_payload(byte(&mut r, 3)?);
    r.skip_bits(1)?; // ExtendedDescriptor
    let long = r.read_bit()?;
    let stream_index = byte(&mut r, 3)?;
    let layout = if long {
        let presentations = byte(&mut r, 5)? + 1;
        let l = layout(&mut r, presentations)?;
        r.skip_bits(u64::from(presentations))?; // IDTagPresent flags
        Some(l)
    } else {
        None
    };
    Ok(DtsUhdConfig {
        decoder_profile,
        frame_duration: u32::try_from(frame_duration).unwrap_or(0),
        max_payload,
        stream_index,
        layout,
    })
}

/// Reads a frame's table of contents as far as the stream parameters (tables 6-11 and 6-12).
pub fn parse_frame(data: &[u8]) -> Result<DtsUhdFrame, Error> {
    let mut r = BitReader::new(data);
    let sync = match small(&mut r, 32)? {
        SYNC => true,
        NON_SYNC => false,
        _ => return Err(invalid("a DTS-UHD frame without its sync word")),
    };
    let toc_size = variable_length(&mut r, [5, 8, 10, 12])? + 1;
    let stream = if sync {
        Some(stream_parameters(&mut r)?)
    } else {
        None
    };
    Ok(DtsUhdFrame {
        sync,
        toc_size,
        stream,
    })
}

/// A sync frame's stream parameters (table 6-12), after its table of contents' size.
fn stream_parameters(r: &mut BitReader<'_>) -> Result<DtsUhdStream, Error> {
    let channel_mix_only = r.read_bit()?;
    let version = if channel_mix_only {
        (2, 0)
    } else {
        // 6 or 12 bits, half for the major version less 2 and half for the minor.
        let half = if r.read_bit()? { 3 } else { 6 };
        let code = small(r, 2 * half)?;
        ((code >> half) + 2, code & ((1 << half) - 1))
    };
    let base = match r.read_bits(2)? {
        0 => 512,
        1 => 480,
        2 => 384,
        _ => {
            return Err(invalid(
                "a DTS-UHD base duration the specification reserves",
            ));
        }
    };
    let frame_duration = base * (small(r, 3)? + 1);
    let clock_rate = match r.read_bits(2)? {
        0 => 32_000,
        1 => 44_100,
        2 => 48_000,
        _ => {
            return Err(invalid(
                "a DTS-UHD clock rate the specification leaves unused",
            ));
        }
    };
    // The time stamp (5.2.3.2): its presence flag, then 36 bits if present. It has no predefined
    // value in sync frames, so no update flag of its own.
    if r.read_bit()? {
        r.skip_bits(36)?;
    }
    let sample_rate = clock_rate << r.read_bits(2)?;
    Ok(DtsUhdStream {
        channel_mix_only,
        version,
        frame_duration,
        clock_rate,
        sample_rate,
    })
}

/// The presentation count's following fields both forms share: channel mask, base sample rate
/// and its multiplier, and representation type.
fn layout(r: &mut BitReader<'_>, presentations: u8) -> Result<DtsUhdLayout, Error> {
    let channel_mask = small(r, 32)?;
    let base: u32 = if r.read_bit()? { 48_000 } else { 44_100 };
    let sample_rate = base << r.read_bits(2)?;
    Ok(DtsUhdLayout {
        presentations,
        channel_mask,
        sample_rate,
        representation_type: byte(r, 3)?,
    })
}

/// The maximum payload by `MaxPayloadCode` (table B-4); 7 is reserved.
fn max_payload(code: u8) -> Option<u32> {
    (code < 7).then(|| 2048 << code)
}

/// A variable-length field (table 5-2): a prefix of 1 to 3 bits picks one of four widths from
/// `widths`, and the value adds the sizes of the shorter ranges before it.
fn variable_length(r: &mut BitReader<'_>, widths: [u32; 4]) -> Result<u32, Error> {
    let (index, used) = match r.peek_bits(3)? {
        0..=3 => (0, 1),
        4 | 5 => (1, 2),
        6 => (2, 3),
        _ => (3, 3),
    };
    r.skip_bits(used)?;
    let offset: u32 = widths.iter().take(index).map(|&w| 1 << w).sum();
    let width = widths.get(index).copied().unwrap_or(0);
    Ok(offset + small(r, width)?)
}

#[cfg(test)]
mod tests;
