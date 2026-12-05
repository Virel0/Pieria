//! Opus's identification header: `OpusHead` as Ogg and Matroska carry it (RFC 7845, 5.1), and
//! MP4's `dOps` box, which holds the same fields big-endian (Encapsulation of Opus in ISO Base
//! Media File Format, version 0.6.8, 4.3.2).

use pieria_core::Error;

use crate::invalid;

/// The magic signature `OpusHead` starts with.
pub const MAGIC: [u8; 8] = *b"OpusHead";

/// What an Opus identification header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpusConfig {
    /// Output channels.
    pub channels: u8,
    /// Samples at 48 kHz to drop from the start of the decoded output.
    pub pre_skip: u16,
    /// The sample rate of the original input, for information only; 0 if unknown. Opus always
    /// decodes at 48 kHz.
    pub input_sample_rate: u32,
    /// Gain to apply to the output, in 1/256 dB.
    pub output_gain: i16,
    /// How channels are mapped: 0 mono or stereo, 1 Vorbis order surround up to 7.1, 2
    /// ambisonics, 255 unspecified.
    pub mapping_family: u8,
    /// The channel mapping table, for every family but 0.
    pub mapping: Option<ChannelMapping>,
}

/// A channel mapping table (RFC 7845, 5.1.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelMapping {
    /// Opus streams in each packet.
    pub streams: u8,
    /// How many of them are stereo.
    pub coupled: u8,
    /// For each output channel, the decoded channel it takes, or 255 for silence.
    pub map: Vec<u8>,
}

/// Reads an `OpusHead` packet: Ogg's first packet, or Matroska's codec private data.
pub fn parse_opus_head(data: &[u8]) -> Result<OpusConfig, Error> {
    let rest = data
        .strip_prefix(&MAGIC)
        .ok_or(invalid("an Opus header without its magic signature"))?;
    let (&version, rest) = rest.split_first().ok_or(short(data))?;
    // RFC 7845: the upper four bits are the major version; 0 is this specification's.
    if version >= 16 {
        return Err(Error::Unsupported {
            at: 8,
            what: "an Opus header of an incompatible version",
        });
    }
    let fields = rest.first_chunk::<10>().ok_or(short(data))?;
    let [channels, s0, s1, r0, r1, r2, r3, g0, g1, mapping_family] = *fields;
    config(
        channels,
        u16::from_le_bytes([s0, s1]),
        u32::from_le_bytes([r0, r1, r2, r3]),
        i16::from_le_bytes([g0, g1]),
        mapping_family,
        rest.get(10..).unwrap_or_default(),
    )
}

/// Reads a `dOps` box's body.
pub fn parse_dops(data: &[u8]) -> Result<OpusConfig, Error> {
    let fields = data.first_chunk::<11>().ok_or(short(data))?;
    let [
        version,
        channels,
        s0,
        s1,
        r0,
        r1,
        r2,
        r3,
        g0,
        g1,
        mapping_family,
    ] = *fields;
    if version != 0 {
        return Err(Error::Unsupported {
            at: 0,
            what: "a dOps box version other than 0",
        });
    }
    config(
        channels,
        u16::from_be_bytes([s0, s1]),
        u32::from_be_bytes([r0, r1, r2, r3]),
        i16::from_be_bytes([g0, g1]),
        mapping_family,
        data.get(11..).unwrap_or_default(),
    )
}

/// Checks the fields both forms share and reads the mapping table from `table`.
fn config(
    channels: u8,
    pre_skip: u16,
    input_sample_rate: u32,
    output_gain: i16,
    mapping_family: u8,
    table: &[u8],
) -> Result<OpusConfig, Error> {
    let allowed = match mapping_family {
        0 => 1..=2,
        1 => 1..=8,
        _ => 1..=255,
    };
    if !allowed.contains(&channels) {
        return Err(invalid(
            "an Opus channel count its mapping family doesn't allow",
        ));
    }
    let mapping = if mapping_family == 0 {
        None
    } else {
        Some(mapping_table(channels, table)?)
    };
    Ok(OpusConfig {
        channels,
        pre_skip,
        input_sample_rate,
        output_gain,
        mapping_family,
        mapping,
    })
}

/// Reads a channel mapping table for `channels` output channels (RFC 7845, 5.1.1).
fn mapping_table(channels: u8, table: &[u8]) -> Result<ChannelMapping, Error> {
    let (&streams, rest) = table.split_first().ok_or(short(table))?;
    let (&coupled, rest) = rest.split_first().ok_or(short(table))?;
    let decoded = u16::from(streams) + u16::from(coupled);
    if streams == 0 || coupled > streams || decoded > 255 {
        return Err(invalid("an Opus stream count the specification forbids"));
    }
    let map = rest
        .get(..usize::from(channels))
        .ok_or(short(table))?
        .to_vec();
    if map.iter().any(|&i| i != 255 && u16::from(i) >= decoded) {
        return Err(invalid(
            "an Opus channel mapped to a channel no stream decodes",
        ));
    }
    Ok(ChannelMapping {
        streams,
        coupled,
        map,
    })
}

fn short(data: &[u8]) -> Error {
    Error::Truncated {
        at: u64::try_from(data.len()).unwrap_or(u64::MAX),
    }
}

#[cfg(test)]
mod tests;
