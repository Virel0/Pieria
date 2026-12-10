//! OBU framing (AV1 specification 5.3, 6.2 and annex B): headers, the low overhead bitstream
//! format MP4 and Matroska samples use, the length delimited format of annex B, and temporal
//! units.

use pieria_core::{Error, Limits};

/// The OBU types of table 6.2.2's syntax, as `obu_type` codes them.
pub mod kind {
    /// `OBU_SEQUENCE_HEADER`.
    pub const SEQUENCE_HEADER: u8 = 1;
    /// `OBU_TEMPORAL_DELIMITER`.
    pub const TEMPORAL_DELIMITER: u8 = 2;
    /// `OBU_FRAME_HEADER`.
    pub const FRAME_HEADER: u8 = 3;
    /// `OBU_TILE_GROUP`.
    pub const TILE_GROUP: u8 = 4;
    /// `OBU_METADATA`.
    pub const METADATA: u8 = 5;
    /// `OBU_FRAME`: a frame header and a tile group in one.
    pub const FRAME: u8 = 6;
    /// `OBU_REDUNDANT_FRAME_HEADER`.
    pub const REDUNDANT_FRAME_HEADER: u8 = 7;
    /// `OBU_TILE_LIST`, for large scale tile decoding.
    pub const TILE_LIST: u8 = 8;
    /// `OBU_PADDING`.
    pub const PADDING: u8 = 15;
}

/// One open bitstream unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Obu<'a> {
    /// Its type: 1 sequence header, 2 temporal delimiter, 5 metadata, 6 frame… (see [`kind`]).
    pub obu_type: u8,
    /// Whether it has an extension header (`obu_extension_flag`).
    pub has_extension: bool,
    /// Its temporal layer, 0 without an extension header.
    pub temporal_id: u8,
    /// Its spatial layer, 0 without an extension header.
    pub spatial_id: u8,
    /// Where its header starts, in bytes from the start of the data it was split from.
    pub offset: usize,
    /// Where its payload starts, likewise.
    pub payload_offset: usize,
    /// What follows its header and size.
    pub payload: &'a [u8],
}

/// Splits `data`, in the low overhead bitstream format (5.2), into OBUs (5.3.1). An OBU without
/// a size runs to the end of `data`.
pub fn obus(data: &[u8]) -> Result<Vec<Obu<'_>>, Error> {
    obus_within(data, &Limits::default())
}

/// As [`obus`], holding the number of OBUs within `limits`.
pub fn obus_within<'a>(data: &'a [u8], limits: &Limits) -> Result<Vec<Obu<'a>>, Error> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        limits.elements(count(out.len() + 1), offset(pos))?;
        let obu = one(data, pos, data.len())?;
        pos = obu.payload_offset + obu.payload.len();
        out.push(obu);
    }
    Ok(out)
}

/// Splits `data`, in the length delimited format of annex B, into temporal units, each a list
/// of its OBUs, with offsets from the start of `data`. An OBU's `obu_size`, when it has one,
/// must agree with its `obu_length`.
pub fn annex_b<'a>(data: &'a [u8], limits: &Limits) -> Result<Vec<Vec<Obu<'a>>>, Error> {
    let mut units = Vec::new();
    let mut obus = 0usize;
    let mut pos = 0;
    while pos < data.len() {
        limits.elements(count(units.len() + 1), offset(pos))?;
        let (unit_end, mut at) = sized(data, pos, data.len())?;
        let mut unit = Vec::new();
        while at < unit_end {
            let (frame_end, start) = sized(data, at, unit_end)?;
            frame_unit(data, start, frame_end, limits, &mut obus, &mut unit)?;
            at = frame_end;
        }
        units.push(unit);
        pos = unit_end;
    }
    Ok(units)
}

/// The OBUs of the frame unit `data[pos..end]`, each after its `obu_length`, added to `unit`,
/// `obus` counting them all.
fn frame_unit<'a>(
    data: &'a [u8],
    mut pos: usize,
    end: usize,
    limits: &Limits,
    obus: &mut usize,
    unit: &mut Vec<Obu<'a>>,
) -> Result<(), Error> {
    while pos < end {
        *obus += 1;
        limits.elements(count(*obus), offset(pos))?;
        let (obu_end, start) = sized(data, pos, end)?;
        let obu = one(data, start, obu_end)?;
        if obu.payload_offset + obu.payload.len() != obu_end {
            return Err(Error::Invalid {
                at: offset(start),
                what: "an OBU whose size disagrees with its obu_length",
            });
        }
        unit.push(obu);
        pos = obu_end;
    }
    Ok(())
}

/// Splits `data`, in the low overhead bitstream format, into temporal units: each starts at a
/// temporal delimiter OBU (7.5). OBUs before the first delimiter make a unit of their own.
pub fn temporal_units<'a>(data: &'a [u8], limits: &Limits) -> Result<Vec<&'a [u8]>, Error> {
    let mut starts = Vec::new();
    for obu in obus_within(data, limits)? {
        if obu.obu_type == kind::TEMPORAL_DELIMITER || starts.is_empty() {
            starts.push(obu.offset);
        }
    }
    let mut units = Vec::with_capacity(starts.len());
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(data.len());
        units.push(data.get(start..end).unwrap_or_default());
    }
    Ok(units)
}

/// A leb128 size at `pos` within `data[..end]`: where the sized part ends and where it starts.
fn sized(data: &[u8], pos: usize, end: usize) -> Result<(usize, usize), Error> {
    let at = offset(pos);
    let rest = data.get(pos..end).ok_or(Error::Truncated { at })?;
    let (size, after) = leb128(rest).ok_or(Error::Invalid {
        at,
        what: "a size that isn't a valid leb128",
    })?;
    let start = end - after.len();
    let size = usize::try_from(size).map_err(|_| Error::Truncated { at })?;
    let stop = start
        .checked_add(size)
        .filter(|&s| s <= end)
        .ok_or(Error::Truncated { at })?;
    Ok((stop, start))
}

/// The OBU starting at `pos`, within `data[..end]`.
fn one(data: &[u8], pos: usize, end: usize) -> Result<Obu<'_>, Error> {
    let at = offset(pos);
    let rest = data.get(pos..end).ok_or(Error::Truncated { at })?;
    let (&header, mut tail) = rest.split_first().ok_or(Error::Truncated { at })?;
    if header & 0x80 != 0 {
        return Err(Error::Invalid {
            at,
            what: "an OBU with its forbidden bit set",
        });
    }
    let has_extension = header & 0x04 != 0;
    let (mut temporal_id, mut spatial_id) = (0, 0);
    if has_extension {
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
    Ok(Obu {
        obu_type: (header >> 3) & 0x0F,
        has_extension,
        temporal_id,
        spatial_id,
        offset: pos,
        payload_offset: end - tail.len(),
        payload,
    })
}

/// A little-endian base-128 number of up to eight bytes, and what follows it (4.10.5). Values
/// above 32 bits break bitstream conformance and are refused.
pub(crate) fn leb128(data: &[u8]) -> Option<(u64, &[u8])> {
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

fn offset(pos: usize) -> u64 {
    u64::try_from(pos).unwrap_or(u64::MAX)
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}
