//! An access unit's framing around its blocks: where each substream's segment lies and the
//! checks and flags its directory entry gives (Dolby's description, sections 4.5 and 4.6), how
//! a segment ends, and which channels each substream may code.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::MAX_DECODED;
use crate::check;
use crate::restart::Restart;
use crate::sync::{MAX_SUBSTREAMS, Unit};

/// The stream terminator that may follow the last access unit's padding (section 4.6).
const TERMINATOR: u64 = 0x348D3;

/// The first and last channel each substream of a presentation was seen to code: substream 0
/// channels 0 and 1, substream 1 channels 2 to 5, substream 2 channels 6 and 7, in every stream
/// observed (`docs/observations/truehd-decoding.md`, "Rederivation").
const SPLIT: [(usize, usize); MAX_DECODED] = [(0, 1), (2, 5), (6, 7)];

/// Where each substream's segment lies in `data`, without its checks, which are made. A
/// segment without a parity and CRC, never observed, is refused as damage: nothing tells it
/// from a false sync, whose check nibble passes one time in 16. A directory entry that says a
/// segment has a restart header in a unit without a major sync, or none in a unit with one,
/// breaks the description's rules (section 4.5.2), and is damage.
pub(super) fn segments(
    data: &[u8],
    unit: &Unit,
) -> Result<[(usize, usize); MAX_SUBSTREAMS], Error> {
    let mut segments = [(0, 0); MAX_SUBSTREAMS];
    let mut from = unit.start;
    for (entry, segment) in unit.entries.iter().zip(&mut segments) {
        if entry.end == 0 {
            break;
        }
        if !entry.checked {
            return Err(invalid("a TrueHD substream without a CRC, never observed"));
        }
        if entry.restart_nonexistent == unit.major.is_some() {
            return Err(invalid(
                "a TrueHD substream whose restart flag disagrees with its sync",
            ));
        }
        let to = entry.end - 2;
        let bytes = data.get(from..to).unwrap_or_default();
        let stored = data.get(to..entry.end).unwrap_or_default();
        let (crc, parity) = check::segment_checks(bytes);
        if stored != [parity, crc] {
            return Err(invalid("a TrueHD substream whose parity or CRC fails"));
        }
        *segment = (from, to);
        from = entry.end;
    }
    Ok(segments)
}

/// How many matrix channels the presentation that substreams `0..restarts.len()` give has,
/// if each codes the channels it was seen to code; a lone substream may code one channel.
/// Anything else was never observed, and is refused.
pub(super) fn width(restarts: &[Restart]) -> Result<usize, Error> {
    let mono = restarts.len() == 1;
    for (restart, &(min, max)) in restarts.iter().zip(&SPLIT) {
        let last = restart.max_channel;
        if restart.min_channel != min || !(last == max || (mono && last == 0)) {
            return Err(Error::Unsupported {
                at: 0,
                what: "a TrueHD substream whose channels weren't observed",
            });
        }
    }
    let top = restarts.last().ok_or(invalid(
        "a TrueHD access unit before its substreams' restart headers",
    ))?;
    Ok(top.max_matrix_channel + 1)
}

/// The number of samples the stream's terminator says were added, if the segment's last block,
/// ending at bit `pos`, is followed by one after its padding; else 0, for blocks that end in the
/// segment's last 16-bit word.
pub(super) fn end_of_segment(segment: &[u8], pos: u64) -> Result<usize, Error> {
    let total = u64::try_from(segment.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(8);
    let padded = pos.div_ceil(16) * 16;
    if padded == total {
        return Ok(0);
    }
    if padded + 32 == total {
        let mut r = reader_at(segment, padded)?;
        if r.read_bits(18)? == TERMINATOR {
            let zeros = if r.read_bit()? { r.read_bits(13)? } else { 0 };
            return Ok(usize::try_from(zeros).unwrap_or(usize::MAX));
        }
    }
    Err(invalid(
        "a TrueHD substream whose blocks don't fill its segment",
    ))
}

/// A reader of `data` at bit `pos`.
pub(super) fn reader_at(data: &[u8], pos: u64) -> Result<BitReader<'_>, Error> {
    let mut r = BitReader::new(data);
    r.skip_bits(pos)?;
    Ok(r)
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
