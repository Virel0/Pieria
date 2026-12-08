//! Filling a frame: the SNR offset of each block that uses the most bits the frame has without
//! going over, and, for AC-3, keeps to 4.5's limits on where blocks fall: the header and
//! blocks 0 and 1 within the first 5/8 of the frame, and block 5's mantissas, the auxiliary
//! data (the unused bits) and the error check within the last 3/8.
//!
//! Every block takes the same offset unless a limit is broken. Blocks 0 and 1 that run past
//! 5/8 take a lower offset of their own (AC-3 sends offsets in any block) and the blocks after
//! them the highest that still fits; block 5's mantissas too long for the last 3/8 take a lower
//! one. A frame whose blocks end well before 5/8, so that the unused bits would make the last
//! part longer than 3/8, gets skip fields (`skipl`, up to 511 bytes in each block, from block 5
//! back) that move block 5's mantissas past the 5/8 mark.

use std::cell::Cell;

use super::allocate::{MAX_OFFSET, largest};
use super::frame::BLOCKS;
use crate::crc::first_part;

/// Each block's combined SNR offset and the bytes of its skip field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Fill {
    pub(crate) offsets: [u16; BLOCKS],
    pub(crate) skip: [u16; BLOCKS],
}

/// The bits after the last block: `auxdatae`, then `crcrsv` (AC-3) or `encinfo` (E-AC-3), and
/// `crc2`.
pub(crate) const CLOSING: usize = 18;

/// How many offsets' mantissa bits are kept: a search over 1,024 offsets tries 11.
const KEPT: usize = 16;

/// The most bytes a skip field holds.
const MAX_SKIP: usize = 511;

/// How far a skip field can overshoot what it is asked to fill: its 9-bit length and up to 7
/// bits of rounding to a byte, less the bit asked for.
const OVERSHOOT: usize = 15;

/// The filling of a frame of `total` bits. `side` gives the header's bits and then each
/// block's side information for some filling; `mantissas` each block's mantissa bits at one
/// offset. `None` if the side information alone doesn't fit.
pub(crate) fn fill(
    ac3: bool,
    total: usize,
    side: impl Fn(&Fill) -> [usize; BLOCKS + 1],
    mantissas: impl Fn(u16) -> [usize; BLOCKS],
) -> Option<Fill> {
    // The searches below come back to offsets they have tried, so the last few answers are
    // kept.
    let known = Cell::new([None::<(u16, [usize; BLOCKS])>; KEPT]);
    let next = Cell::new(0usize);
    let mantissas = |v: u16| {
        let kept = known.get();
        if let Some((_, m)) = kept.iter().flatten().find(|(w, _)| *w == v) {
            return *m;
        }
        let m = mantissas(v);
        let mut kept = kept;
        if let Some(slot) = kept.get_mut(next.get() % KEPT) {
            *slot = Some((v, m));
        }
        known.set(kept);
        next.set(next.get() + 1);
        m
    };
    let measure = |f: &Fill| -> Layout {
        let mut bits = [0usize; BLOCKS];
        let mut cache: Option<(u16, [usize; BLOCKS])> = None;
        for (b, (slot, &v)) in bits.iter_mut().zip(&f.offsets).enumerate() {
            let m = match cache {
                Some((cv, m)) if cv == v => m,
                _ => mantissas(v),
            };
            cache = Some((v, m));
            *slot = m.get(b).copied().unwrap_or(0);
        }
        Layout {
            side: side(f),
            mantissas: bits,
        }
    };
    let uniform = |v: u16| Fill {
        offsets: [v; BLOCKS],
        skip: [0; BLOCKS],
    };
    let fits = |l: &Layout| l.total() <= total;
    // With one offset for every block the side information is the same whatever it is.
    let fixed = side(&uniform(0)).iter().sum::<usize>() + CLOSING;
    let budget = total.checked_sub(fixed)?;
    let v = largest(0, MAX_OFFSET, |v| {
        mantissas(v).iter().sum::<usize>() <= budget
    })?;
    let mut f = uniform(v);
    if !ac3 {
        return Some(f);
    }
    let boundary = 8 * first_part(total / 8);
    if measure(&f).first_two() > boundary {
        let with = |x: u16, y: u16| Fill {
            offsets: [x, x, y, y, y, y],
            skip: [0; BLOCKS],
        };
        let low = largest(0, v, |x| {
            let l = measure(&with(x, v));
            l.first_two() <= boundary && fits(&l)
        })?;
        let rest = largest(v, MAX_OFFSET, |y| fits(&measure(&with(low, y)))).unwrap_or(v);
        f = with(low, rest);
    }
    let room = total - boundary;
    let last_fits = |l: &Layout| l.last_part() + OVERSHOOT <= room;
    if !last_fits(&measure(&f)) {
        let top = f.offsets.get(4).copied().unwrap_or(0);
        let mut trial = f;
        let z = largest(0, top, |z| {
            trial.offsets[5] = z;
            let l = measure(&trial);
            last_fits(&l) && fits(&l)
        })?;
        f.offsets[5] = z;
    }
    let l = measure(&f);
    f.skip = skips(boundary.saturating_sub(l.last_start()));
    Some(f)
}

/// The skip fields, from block 5 back, that move block 5's mantissas on by at least `bits`.
fn skips(mut bits: usize) -> [u16; BLOCKS] {
    let mut skip = [0u16; BLOCKS];
    for s in skip.iter_mut().rev() {
        if bits == 0 {
            break;
        }
        // A field of n bytes adds its 9-bit length and 8n bits.
        let bytes = bits.saturating_sub(9).div_ceil(8).min(MAX_SKIP);
        *s = bytes as u16;
        bits = bits.saturating_sub(9 + 8 * bytes);
    }
    skip
}

/// Where a frame's bits go.
struct Layout {
    /// The header's bits, then each block's side information.
    side: [usize; BLOCKS + 1],
    /// Each block's mantissas.
    mantissas: [usize; BLOCKS],
}

impl Layout {
    fn total(&self) -> usize {
        self.side.iter().sum::<usize>() + self.mantissas.iter().sum::<usize>() + CLOSING
    }

    /// The bits of the header and blocks 0 and 1.
    fn first_two(&self) -> usize {
        self.side.iter().take(3).sum::<usize>() + self.mantissas.iter().take(2).sum::<usize>()
    }

    /// Where block 5's mantissas start.
    fn last_start(&self) -> usize {
        self.side.iter().sum::<usize>() + self.mantissas.iter().take(BLOCKS - 1).sum::<usize>()
    }

    /// The bits of block 5's mantissas and what follows them, the unused bits aside.
    fn last_part(&self) -> usize {
        self.mantissas.last().copied().unwrap_or(0) + CLOSING
    }
}

#[cfg(test)]
mod tests;
