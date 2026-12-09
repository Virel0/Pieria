//! Scaling matrices, as sequence and picture parameter sets carry them (ITU-T H.264, 7.3.2.1.1.1
//! and 7.4.2.1.1, tables 7-2 to 7-4).

use pieria_bits::BitReader;
use pieria_core::Error;

use super::sps::Ranges;
use crate::invalid;

/// Default_4x4_Intra and Default_4x4_Inter (table 7-3), in scan order.
const DEFAULT_4X4: [[u8; 16]; 2] = [
    [
        6, 13, 13, 20, 20, 20, 28, 28, 28, 28, 32, 32, 32, 37, 37, 42,
    ],
    [
        10, 14, 14, 20, 20, 20, 24, 24, 24, 24, 27, 27, 27, 30, 30, 34,
    ],
];

/// Default_8x8_Intra and Default_8x8_Inter (table 7-4), in scan order.
const DEFAULT_8X8: [[u8; 64]; 2] = [
    [
        6, 10, 10, 13, 11, 13, 16, 16, 16, 16, 18, 18, 18, 18, 18, 23, 23, 23, 23, 23, 23, 25, 25,
        25, 25, 25, 25, 25, 27, 27, 27, 27, 27, 27, 27, 27, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31,
        31, 31, 31, 33, 33, 33, 33, 33, 36, 36, 36, 36, 38, 38, 38, 40, 40, 42,
    ],
    [
        9, 13, 13, 15, 13, 15, 17, 17, 17, 17, 19, 19, 19, 19, 19, 21, 21, 21, 21, 21, 21, 22, 22,
        22, 22, 22, 22, 22, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27,
        27, 27, 27, 28, 28, 28, 28, 28, 30, 30, 30, 30, 32, 32, 32, 33, 33, 35,
    ],
];

/// The twelve scaling lists a picture is decoded with: six 4x4 (intra Y, Cb, Cr, then inter Y,
/// Cb, Cr) and six 8x8 (intra Y, inter Y, intra Cb, inter Cb, intra Cr, inter Cr), the order of
/// table 7-2. Each list is in the order the bitstream codes it, the zig-zag or field scan of
/// clause 8.5.6, not in raster order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScalingLists {
    /// The 4x4 lists, `ScalingList4x4`.
    pub list_4x4: [[u8; 16]; 6],
    /// The 8x8 lists, `ScalingList8x8`.
    pub list_8x8: [[u8; 64]; 6],
}

impl ScalingLists {
    /// Flat_4x4_16 and Flat_8x8_16: every entry 16, as when no matrix is sent.
    pub const FLAT: Self = Self {
        list_4x4: [[16; 16]; 6],
        list_8x8: [[16; 64]; 6],
    };
}

/// A scaling matrix a parameter set sends: which lists it carries, and every list after the
/// fall-back rules of table 7-2 fill in the ones it leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScalingMatrix {
    /// Bit `i` set when list `i` (table 7-2's index, 0 to 11) is in the bitstream:
    /// `seq_scaling_list_present_flag[i]` or `pic_scaling_list_present_flag[i]`.
    pub present: u16,
    /// Bit `i` set when list `i` was sent as "use the default list"
    /// (`UseDefaultScalingMatrix4x4Flag` or `UseDefaultScalingMatrix8x8Flag`).
    pub use_default: u16,
    /// The lists to decode with, the fall-back rules applied.
    pub lists: ScalingLists,
}

/// Reads a scaling matrix's lists, `count` of them (6, 8 or 12), and fills in the rest by
/// fall-back rule A (`sequence` None, from the default lists) or rule B (from the sequence's
/// lists).
pub(crate) fn read(
    r: &mut BitReader<'_>,
    count: usize,
    sequence: Option<&ScalingLists>,
    ranges: Ranges,
) -> Result<ScalingMatrix, Error> {
    let mut m = ScalingMatrix {
        present: 0,
        use_default: 0,
        lists: ScalingLists::FLAT,
    };
    for i in 0..12 {
        let sent = i < count && r.read_bit()?;
        let defaulted = if i < 6 {
            // Intra Y, Cb, Cr, then inter: Cb and Cr fall back to the list before them.
            let lists = &mut m.lists.list_4x4;
            let earlier = i.checked_sub(1).filter(|_| i % 3 != 0);
            let earlier = earlier.and_then(|e| lists.get(e)).copied();
            let from_sequence = sequence.and_then(|s| s.list_4x4.get(i)).copied();
            one(
                r,
                sent,
                lists,
                i,
                &DEFAULT_4X4,
                earlier.or(from_sequence),
                ranges,
            )?
        } else {
            // Intra and inter Y, then Cb's pair and Cr's, each falling back to the pair before.
            let lists = &mut m.lists.list_8x8;
            let slot = i - 6;
            let earlier = slot.checked_sub(2).and_then(|e| lists.get(e)).copied();
            let from_sequence = sequence.and_then(|s| s.list_8x8.get(slot)).copied();
            one(
                r,
                sent,
                lists,
                slot,
                &DEFAULT_8X8,
                earlier.or(from_sequence),
                ranges,
            )?
        };
        if sent {
            m.present |= 1 << i;
        }
        if defaulted {
            m.use_default |= 1 << i;
        }
    }
    Ok(m)
}

/// Sets list `slot` of `lists`: read when `sent`, else the list it `falls_back` to (an earlier
/// one, or the sequence's), else the default for its kind (intra for the first three 4x4 slots
/// and the even 8x8 ones). True when the list was sent as "use the default".
fn one<const N: usize>(
    r: &mut BitReader<'_>,
    sent: bool,
    lists: &mut [[u8; N]; 6],
    slot: usize,
    defaults: &[[u8; N]; 2],
    falls_back: Option<[u8; N]>,
    ranges: Ranges,
) -> Result<bool, Error> {
    let kind = if N == 16 { slot / 3 } else { slot % 2 };
    let default = defaults.get(kind).copied().unwrap_or([16; N]);
    let mut defaulted = false;
    let list = if sent {
        let mut list = [0; N];
        defaulted = read_list(r, &mut list, ranges)?;
        if defaulted { default } else { list }
    } else {
        falls_back.unwrap_or(default)
    };
    if let Some(out) = lists.get_mut(slot) {
        *out = list;
    }
    Ok(defaulted)
}

/// Reads one `scaling_list()` into `list` (7.3.2.1.1.1); true when it says to use the default
/// list instead.
fn read_list(r: &mut BitReader<'_>, list: &mut [u8], ranges: Ranges) -> Result<bool, Error> {
    let (mut last, mut next) = (8i64, 8i64);
    for j in 0..list.len() {
        if next != 0 {
            let delta = r.read_se()?;
            if ranges == Ranges::Checked && !(-128..=127).contains(&delta) {
                return Err(invalid("a scaling list delta outside -128 to 127"));
            }
            next = (last + delta + 256).rem_euclid(256);
            if j == 0 && next == 0 {
                return Ok(true);
            }
        }
        if next != 0 {
            last = next;
        }
        if let Some(entry) = list.get_mut(j) {
            *entry = u8::try_from(last).unwrap_or(0);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
