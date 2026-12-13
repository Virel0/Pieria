//! Checking the driver's H.264 and H.265 output as Annex B byte streams (H.264 and H.265
//! Annex B: NAL units, each after a `00 00 01` start code, which a zero byte may precede). The
//! driver is trusted no more than a file: a picture must hold slices of the kind its place in
//! the segment calls for, and nothing that would break a segment standing alone.

use pieria_headers::hevc::parse_sps;

use crate::{Codec, Error, Settings};

const SLICE: u8 = 1;
const IDR_SLICE: u8 = 5;
const SEI: u8 = 6;
const SPS: u8 = 7;
const PPS: u8 = 8;
const FILLER: u8 = 12;

/// H.265's NAL unit types (H.265 table 7-1).
const HEVC_IDR_W_RADL: u8 = 19;
const HEVC_IDR_N_LP: u8 = 20;
/// The last of TRAIL, TSA, STSA and RADL: the slices that may follow an IDR picture.
const HEVC_LAST_LEADING_OR_TRAILING: u8 = 7;
const HEVC_VPS: u8 = 32;
const HEVC_SPS: u8 = 33;
const HEVC_PPS: u8 = 34;
const HEVC_FILLER: u8 = 38;
const HEVC_PREFIX_SEI: u8 = 39;
const HEVC_SUFFIX_SEI: u8 = 40;

/// The `nal_unit_type` of each NAL unit in `data`, which must start with a start code.
pub(crate) fn nal_types(data: &[u8]) -> Result<Vec<u8>, Error> {
    Ok(units(data)?
        .iter()
        .map(|unit| unit.first().map_or(0, |b| b & 0x1f))
        .collect())
}

/// H.265's `nal_unit_type` of each NAL unit in `data`, which must start with a start code and
/// whose units must each have their two-byte header.
fn hevc_nal_types(data: &[u8]) -> Result<Vec<u8>, Error> {
    units(data)?
        .iter()
        .map(|unit| match unit.get(..2) {
            Some(&[first, _]) => Ok((first >> 1) & 0x3f),
            _ => Err(Error::Driver("a NAL unit shorter than its header")),
        })
        .collect()
}

/// The NAL units in `data`, which must start with a start code; each is at least one byte, its
/// forbidden bit clear.
fn units(data: &[u8]) -> Result<Vec<&[u8]>, Error> {
    let mut found = Vec::new();
    let mut at = match start_code(data, 0) {
        Some((0, end)) => end,
        _ => return Err(Error::Driver("output that doesn't start with a start code")),
    };
    loop {
        let next = start_code(data, at);
        let end = next.map_or(data.len(), |(start, _)| start);
        let unit = data.get(at..end).unwrap_or_default();
        let first = *unit.first().ok_or(Error::Driver("an empty NAL unit"))?;
        if first & 0x80 != 0 {
            return Err(Error::Driver("a NAL unit with its forbidden bit set"));
        }
        found.push(unit);
        match next {
            Some((_, after)) => at = after,
            None => return Ok(found),
        }
    }
}

/// The next start code at or after `from`: where its zero bytes begin (taking in one zero byte
/// before `00 00 01`) and where the NAL unit after it begins.
fn start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let tail = data.get(from..)?;
    let found = tail.windows(3).position(|w| w == [0, 0, 1])?;
    let at = from + found;
    let start = if at > from && data.get(at - 1) == Some(&0) {
        at - 1
    } else {
        at
    };
    Some((start, at + 3))
}

/// Checks what the driver gave as the stream's parameter sets: sequence then picture parameter
/// sets and nothing else.
pub(crate) fn check_parameter_sets(data: &[u8]) -> Result<(), Error> {
    let types = nal_types(data)?;
    let only_sets = types.iter().all(|&t| t == SPS || t == PPS);
    if types.first() != Some(&SPS) || !types.contains(&PPS) || !only_sets {
        return Err(Error::Driver(
            "parameter sets other than a sequence then a picture parameter set",
        ));
    }
    Ok(())
}

/// Checks one encoded picture: its slices are all IDR slices when it starts a segment and none
/// are otherwise, and beside them it holds only SEI and filler data, so the parameter sets
/// Pieria puts before each IDR picture are the stream's only ones.
pub(crate) fn check_picture(data: &[u8], starts_segment: bool) -> Result<(), Error> {
    let types = nal_types(data)?;
    let wanted = if starts_segment { IDR_SLICE } else { SLICE };
    let mut slices = 0_usize;
    for t in types {
        match t {
            SEI | FILLER => {}
            t if t == wanted => slices += 1,
            IDR_SLICE => return Err(Error::Driver("an IDR picture inside a segment")),
            SLICE => {
                return Err(Error::Driver(
                    "a segment that doesn't start with an IDR picture",
                ));
            }
            _ => {
                return Err(Error::Driver(
                    "a NAL unit that isn't a slice, SEI or filler",
                ));
            }
        }
    }
    if slices == 0 {
        return Err(Error::Driver("a picture without slices"));
    }
    Ok(())
}

/// Checks what the driver gave as an H.265 stream's parameter sets: a VPS, then an SPS and a PPS
/// and nothing else, the SPS for pictures of `settings`' size in `codec`'s profile, 4:2:0 at its
/// bit depth.
pub(crate) fn check_hevc_parameter_sets(
    data: &[u8],
    codec: Codec,
    settings: &Settings,
) -> Result<(), Error> {
    let wrong = Error::Driver("parameter sets other than a VPS, then an SPS and a PPS");
    let types = hevc_nal_types(data)?;
    let only_sets = types.iter().all(|t| (HEVC_VPS..=HEVC_PPS).contains(t));
    let count = |kind| types.iter().filter(|&&t| t == kind).count();
    if types.first() != Some(&HEVC_VPS) || count(HEVC_SPS) != 1 || count(HEVC_PPS) == 0 {
        return Err(wrong);
    }
    if !only_sets {
        return Err(wrong);
    }
    let sps = units(data)?
        .into_iter()
        .find(|u| u.first().is_some_and(|b| (b >> 1) & 0x3f == HEVC_SPS))
        .ok_or(Error::Driver("parameter sets without an SPS"))?;
    let parsed = parse_sps(sps).map_err(|_| Error::Driver("an SPS that can't be read"))?;
    let depth = u32::from(codec.bit_depth());
    let profile = if codec.ten_bit() { 2 } else { 1 };
    let expected = parsed.profile_idc == profile
        && parsed.chroma_format_idc == 1
        && parsed.bit_depth_luma == depth
        && parsed.bit_depth_chroma == depth
        && (parsed.width, parsed.height) == (settings.width, settings.height);
    if !expected {
        return Err(Error::Driver("an SPS for another profile, format or size"));
    }
    Ok(())
}

/// Checks one encoded H.265 picture: its slices are all IDR slices when it starts a segment,
/// and otherwise slices that may follow one (trailing, sub-layer switching or decodable
/// leading pictures); beside them it holds only SEI and filler data.
pub(crate) fn check_hevc_picture(data: &[u8], starts_segment: bool) -> Result<(), Error> {
    let mut slices = 0_usize;
    for t in hevc_nal_types(data)? {
        match t {
            HEVC_FILLER | HEVC_PREFIX_SEI | HEVC_SUFFIX_SEI => {}
            HEVC_IDR_W_RADL | HEVC_IDR_N_LP if starts_segment => slices += 1,
            HEVC_IDR_W_RADL | HEVC_IDR_N_LP => {
                return Err(Error::Driver("an IDR picture inside a segment"));
            }
            0..=HEVC_LAST_LEADING_OR_TRAILING if !starts_segment => slices += 1,
            0..=HEVC_LAST_LEADING_OR_TRAILING => {
                return Err(Error::Driver(
                    "a segment that doesn't start with an IDR picture",
                ));
            }
            _ => {
                return Err(Error::Driver(
                    "a NAL unit that isn't an IDR or trailing slice, SEI or filler",
                ));
            }
        }
    }
    if slices == 0 {
        return Err(Error::Driver("a picture without slices"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
