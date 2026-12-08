//! A frame's elements other than single channels: channel pairs, data and fill elements, as
//! `docs/observations/aac-syntax.md` lays them out.

use pieria_core::Error;

use super::Fill;
use crate::bits::Bits;
use crate::ics::{Channel, Info, Rate};
use crate::sbr::EXTENSIONS;
use crate::stereo::MidSide;

/// Reads a channel pair: its common window information and M/S flags, if any, then both
/// channels.
pub(super) fn read_pair(
    bits: &mut Bits<'_>,
    rate: &Rate,
    left: &mut Channel,
    right: &mut Channel,
    ms: &mut MidSide,
) -> Result<(), Error> {
    *ms = MidSide::default();
    let mut common = None;
    if bits.bit()? {
        let info = Info::read(bits, rate)?;
        match bits.read(2)? {
            0 => {}
            1 => {
                for flags in ms.flags.iter_mut().take(info.group_count) {
                    for f in flags.iter_mut().take(info.max_sfb) {
                        *f = bits.bit()?;
                    }
                }
            }
            2 => {
                for flags in ms.flags.iter_mut().take(info.group_count) {
                    flags.fill(true);
                }
            }
            _ => return Err(bits.invalid("M/S mask 3")),
        }
        common = Some(info);
    }
    left.read(bits, rate, common)?;
    right.read(bits, rate, common)?;
    if common.is_none() {
        *ms = MidSide::default();
    }
    Ok(())
}

/// Steps over a data stream element: an align flag, a count (255 adds a second), the bytes.
pub(crate) fn skip_data(bits: &mut Bits<'_>) -> Result<(), Error> {
    let align = bits.bit()?;
    let mut count = bits.read(8)? as usize;
    if count == 255 {
        count += bits.read(8)? as usize;
    }
    if align {
        bits.align()?;
    }
    bits.skip(8 * count)
}

/// Reads a fill element: SBR data (extension types 13 and 14,
/// `docs/observations/aac-setup-data.md`) goes to `slot`, and says so; anything else is
/// stepped over. SBR data beyond one per single channel or pair is refused.
pub(super) fn fill(
    bits: &mut Bits<'_>,
    tag: u32,
    slot: Option<&mut Fill>,
    pair: bool,
) -> Result<bool, Error> {
    let count = fill_count(bits, tag)?;
    if !is_sbr(bits, count) {
        bits.skip(8 * count)?;
        return Ok(false);
    }
    let slot = slot.ok_or(bits.invalid("more SBR data than the frame has channels for"))?;
    let out = slot
        .bytes
        .get_mut(..count)
        .ok_or(bits.invalid("a fill element"))?;
    bits.copy(out)?;
    slot.len = count;
    slot.pair = pair;
    Ok(true)
}

/// A fill element's byte count, from its 4-bit `tag` (15 adds a byte, less one).
fn fill_count(bits: &mut Bits<'_>, tag: u32) -> Result<usize, Error> {
    let mut count = tag as usize;
    if count == 15 {
        count += bits.read(8)? as usize;
        count -= 1;
    }
    Ok(count)
}

/// Whether a fill element's `count` bytes, next, are SBR data.
fn is_sbr(bits: &Bits<'_>, count: usize) -> bool {
    count > 0 && EXTENSIONS.iter().any(|&e| bits.peek(4) == u32::from(e))
}

/// Steps over a fill element after its type, and says whether it held no SBR data.
pub(crate) fn skip_fill(bits: &mut Bits<'_>) -> Result<bool, Error> {
    let tag = bits.read(4)?;
    let count = fill_count(bits, tag)?;
    let sbr = is_sbr(bits, count);
    bits.skip(8 * count)?;
    Ok(!sbr)
}
