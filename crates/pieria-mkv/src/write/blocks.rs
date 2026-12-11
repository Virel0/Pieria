//! A block's bytes (RFC 9559, section 10): its header, the lacing that joins several frames into
//! one block (section 10.3), and what a BlockGroup adds around it (section 5.1.3.5), its block
//! additions included.

use pieria_core::Error;

use super::element::{as_u64, bytes, master, number, push_vint, sint, uint};
use crate::{Frame, ids};

/// The most frames one block can hold: its lace count is one byte, less one.
pub(crate) const MAX_LACE: usize = 256;

/// Appends a block's header (track number, timestamp relative to its cluster's, flags) and its
/// lacing to `out`, for `frames`, which share the first's track and timestamp. `keyframe` sets a
/// SimpleBlock's keyframe flag; a Block inside a BlockGroup leaves that bit clear.
pub(crate) fn header(
    out: &mut Vec<u8>,
    frames: &[Frame],
    relative: i16,
    keyframe: bool,
) -> Result<(), Error> {
    let (track, last) = match frames {
        [first, .., last] => (first.track, last),
        [only] => (only.track, only),
        [] => return Ok(()),
    };
    if frames.len() > MAX_LACE {
        return Err(Error::Invalid {
            at: 0,
            what: "a lace of more than 256 frames",
        });
    }
    number(out, track)?;
    out.extend_from_slice(&relative.to_be_bytes());
    let key = if keyframe { 0x80 } else { 0 };
    let laced = frames.get(..frames.len().saturating_sub(1)).unwrap_or(&[]);
    if laced.is_empty() {
        out.push(key);
        return Ok(());
    }
    let count = u8::try_from(laced.len()).unwrap_or(u8::MAX);
    if laced.iter().all(|f| f.data.len() == last.data.len()) {
        // Fixed-size lacing (section 10.3.4): the count alone.
        out.extend_from_slice(&[key | 0x04, count]);
        return Ok(());
    }
    // EBML lacing (section 10.3.3): the first size, then each next as a difference.
    out.extend_from_slice(&[key | 0x06, count]);
    let mut sizes = laced.iter().map(|f| as_u64(f.data.len()));
    let mut before = sizes.next().unwrap_or(0);
    number(out, before)?;
    for size in sizes {
        signed(out, i128::from(size) - i128::from(before))?;
        before = size;
    }
    Ok(())
}

/// Appends a lace size difference as EBML lacing codes it: in the fewest bytes, the value plus
/// 2^(7n-1) - 1 for an n-byte number (RFC 9559, table 37).
fn signed(out: &mut Vec<u8>, diff: i128) -> Result<(), Error> {
    for width in 1..=8u32 {
        let bias = (1i128 << (7 * width - 1)) - 1;
        if (-bias..=bias).contains(&diff) {
            let raw = u64::try_from(diff + bias).unwrap_or(0);
            push_vint(out, raw, width);
            return Ok(());
        }
    }
    Err(Error::Unsupported {
        at: 0,
        what: "laced frames whose sizes differ by 2^55 or more",
    })
}

/// Appends what a BlockGroup holds after its Block: the data it carries beside the block, a
/// reference to another block for a frame that isn't a keyframe, the block's duration and its
/// discard padding, where the frame has them. Each addition's BlockAddID is written even where
/// it's RFC 9559's default of 1, as ffmpeg, observed as a black box, writes it.
pub(crate) fn group_rest(
    out: &mut Vec<u8>,
    frame: &Frame,
    reference: Option<i64>,
) -> Result<(), Error> {
    if !frame.additions.is_empty() {
        master(out, ids::BLOCK_ADDITIONS, |list| {
            frame.additions.iter().try_for_each(|more| {
                master(list, ids::BLOCK_MORE, |m| {
                    uint(m, ids::BLOCK_ADD_ID, more.id)?;
                    bytes(m, ids::BLOCK_ADDITIONAL, &more.data)
                })
            })
        })?;
    }
    if let Some(reference) = reference {
        sint(out, ids::REFERENCE_BLOCK, reference)?;
    }
    if let Some(duration) = frame.duration {
        uint(out, ids::BLOCK_DURATION, duration)?;
    }
    match frame.discard_padding {
        Some(padding) => sint(out, ids::DISCARD_PADDING, padding),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
