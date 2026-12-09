//! Checking the driver's H.264 output as Annex B byte streams (H.264 Annex B: NAL units, each
//! after a `00 00 01` start code, which a zero byte may precede). The driver is trusted no more
//! than a file: a picture must hold slices of the kind its place in the segment calls for, and
//! nothing that would break a segment standing alone.

use crate::Error;

const SLICE: u8 = 1;
const IDR_SLICE: u8 = 5;
const SEI: u8 = 6;
const SPS: u8 = 7;
const PPS: u8 = 8;
const FILLER: u8 = 12;

/// The `nal_unit_type` of each NAL unit in `data`, which must start with a start code.
pub(crate) fn nal_types(data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut types = Vec::new();
    let mut at = match start_code(data, 0) {
        Some((0, end)) => end,
        _ => return Err(Error::Driver("output that doesn't start with a start code")),
    };
    loop {
        let next = start_code(data, at);
        let end = next.map_or(data.len(), |(start, _)| start);
        let header = *data
            .get(at..end)
            .and_then(<[u8]>::first)
            .ok_or(Error::Driver("an empty NAL unit"))?;
        if header & 0x80 != 0 {
            return Err(Error::Driver("a NAL unit with its forbidden bit set"));
        }
        types.push(header & 0x1f);
        match next {
            Some((_, after)) => at = after,
            None => return Ok(types),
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

#[cfg(test)]
mod tests;
