//! A macroblock's counts of coefficients with those of the blocks left of it and above it,
//! gathered once from the picture's grids: each block's `nC` asks for the counts of the two
//! blocks beside it (9.2.1), and read from here they are two bytes at fixed steps from the
//! block's own, with no search for the macroblock across an edge and no test of a place in
//! the grid. CAVLC reads them so; CABAC's `coded_block_flag` contexts read the grid, as a
//! gathering cost them what it saved (`docs/benchmarks/2027-01-02-h264-cpu-neighbours.md`). Where a neighbour is and
//! whether it is there follows 6.4.11.4, found once for the macroblock's left side and once
//! for the side above ([`Current::left_of`], [`Current::above`]). The macroblock's own counts
//! are written here and go to the grids once, at its end.

use super::Place;
use crate::layer::Here;
use crate::picture::{Current, Layout};
use crate::tables::BLOCK_XY;

/// How far apart the rows of luma counts lie here: four blocks and the one left of them, with
/// room to make a place's number one of six bits.
const STEP: usize = 8;

/// How far apart the rows of chroma counts lie here.
const CHROMA_STEP: usize = 4;

/// Where each luma block's count is, by `luma4x4BlkIdx`: after a row for the blocks above and
/// a place for the block to the left.
#[allow(
    clippy::indexing_slicing,
    reason = "worked out at compile time, where an index past a table stops the build"
)]
const LUMA_AT: [u8; 16] = {
    let mut at = [0; 16];
    let mut i = 0;
    while i < 16 {
        at[i] = (STEP * (BLOCK_XY[i].1 as usize + 1) + BLOCK_XY[i].0 as usize + 1) as u8;
        i += 1;
    }
    at
};

/// The counts of a macroblock's blocks and of those beside it.
#[derive(Debug, Clone)]
pub(crate) struct Counts {
    /// Luma, in rows of [`STEP`]: the row above the macroblock, then its four, each after
    /// the block to its left.
    luma: [u8; 64],
    /// Cb and Cr likewise, in rows of [`CHROMA_STEP`].
    chroma: [[u8; 16]; 2],
    /// Whether a luma block's count was set, and a chroma block's.
    set: (bool, bool),
}

impl Default for Counts {
    fn default() -> Self {
        Self {
            luma: [0; 64],
            chroma: [[0; 16]; 2],
            set: (false, false),
        }
    }
}

impl Counts {
    /// The counts around the macroblock at `at`, its own all 0. A block that isn't there
    /// (6.4.11.4) counts `absent`. The luma blocks beside it are read only where `luma`, the
    /// chroma blocks where `chroma`: a macroblock with no such blocks coded asks for none.
    #[inline(always)]
    pub(crate) fn gather<L: Layout>(
        pic: &Current,
        at: Here,
        absent: u8,
        (luma, chroma): (bool, bool),
    ) -> Self {
        let mut c = Self::default();
        if luma {
            // The blocks above a macroblock are one macroblock's last row, side by side.
            let above = pic
                .above::<L>(at, 0)
                .and_then(|i| pic.counts.get(i..)?.first_chunk::<4>());
            if let Some(row) = c.luma.get_mut(1..).and_then(<[u8]>::first_chunk_mut::<4>) {
                *row = above.copied().unwrap_or([absent; 4]);
            }
            let first = pic.left_of::<L>(at, 0);
            for row in 0..4 {
                // In raster order the blocks left of a macroblock are one macroblock's, row
                // under row; in an MBAFF frame each row's is found.
                let left = if L::PAIRS {
                    pic.left_of::<L>(at, row)
                } else {
                    first.map(|i| i + row * pic.w4())
                };
                let left = left.and_then(|i| pic.counts.get(i));
                if let Some(place) = c.luma.get_mut(STEP * (row + 1)) {
                    *place = left.copied().unwrap_or(absent);
                }
            }
        }
        if chroma {
            let above = pic.chroma_above::<L>(at, 0);
            let first = pic.chroma_left_of::<L>(at, 0);
            let second = if L::PAIRS {
                pic.chroma_left_of::<L>(at, 1)
            } else {
                first.map(|i| i + pic.mbs_x * 2)
            };
            let left = [first, second];
            for (own, grid) in c.chroma.iter_mut().zip(&pic.chroma_counts) {
                let above = above.and_then(|i| grid.get(i..)?.first_chunk::<2>());
                if let Some(row) = own.get_mut(1..).and_then(<[u8]>::first_chunk_mut::<2>) {
                    *row = above.copied().unwrap_or([absent; 2]);
                }
                for (row, left) in left.iter().enumerate() {
                    let left = left.and_then(|i| grid.get(i));
                    if let Some(place) = own.get_mut(CHROMA_STEP * (row + 1)) {
                        *place = left.copied().unwrap_or(absent);
                    }
                }
            }
        }
        debug_assert!(c.as_searched::<L>(pic, at, absent, (luma, chroma)));
        c
    }

    /// Whether the counts beside the macroblock are those a search for each block finds
    /// ([`Current::block`], [`Current::chroma_block`]).
    fn as_searched<L: Layout>(
        &self,
        pic: &Current,
        at: Here,
        absent: u8,
        (luma, chroma): (bool, bool),
    ) -> bool {
        let (x, y) = (at.first.0 as isize, at.first.1 as isize);
        let luma_ok = (0..4).all(|i| {
            let count = |nx, ny| {
                let found = pic.block::<L>(nx, ny, at.mb, 0, at.slice);
                found.and_then(|(_, i)| pic.counts.get(i).copied())
            };
            let (left, above) = (count(x - 1, y + i), count(x + i, y - 1));
            let i = i as usize;
            self.luma.get(STEP * (i + 1)) == Some(&left.unwrap_or(absent))
                && self.luma.get(1 + i) == Some(&above.unwrap_or(absent))
        });
        let chroma_ok = (0..2).all(|i| {
            self.chroma
                .iter()
                .zip(&pic.chroma_counts)
                .all(|(own, grid)| {
                    let count = |nx, ny| {
                        let found = pic.chroma_block::<L>(nx, ny, at.mb, at.slice);
                        found.and_then(|(_, i)| grid.get(i).copied())
                    };
                    let (left, above) = (count(x / 2 - 1, y / 2 + i), count(x / 2 + i, y / 2 - 1));
                    let i = i as usize;
                    own.get(CHROMA_STEP * (i + 1)) == Some(&left.unwrap_or(absent))
                        && own.get(1 + i) == Some(&above.unwrap_or(absent))
                })
        });
        (!luma || luma_ok) && (!chroma || chroma_ok)
    }

    /// Where luma block `blk`'s count is.
    #[inline(always)]
    fn luma_at(blk: u8) -> usize {
        usize::from(LUMA_AT.get(usize::from(blk & 15)).copied().unwrap_or(0))
    }

    /// The counts of the blocks left of luma block `blk` and above it.
    #[inline(always)]
    pub(crate) fn luma_beside(&self, blk: u8) -> (u8, u8) {
        let i = Self::luma_at(blk);
        let at = |i: usize| self.luma.get(i & 63).copied().unwrap_or(0);
        (at(i.wrapping_sub(1)), at(i.wrapping_sub(STEP)))
    }

    /// The counts of the blocks left of chroma block `blk` of component `comp` and above it.
    #[inline(always)]
    pub(crate) fn chroma_beside(&self, comp: u8, blk: u8) -> (u8, u8) {
        let i = CHROMA_STEP * (usize::from(blk / 2) + 1) + usize::from(blk % 2) + 1;
        let own = self.chroma.get(usize::from(comp & 1));
        let at = |i: usize| own.and_then(|c| c.get(i & 15)).copied().unwrap_or(0);
        (at(i.wrapping_sub(1)), at(i.wrapping_sub(CHROMA_STEP)))
    }

    /// Sets the count of luma block `blk`.
    #[inline(always)]
    pub(crate) fn set_luma(&mut self, blk: u8, n: u8) {
        if let Some(c) = self.luma.get_mut(Self::luma_at(blk) & 63) {
            *c = n;
        }
        self.set.0 = true;
    }

    /// Sets the count of chroma block `blk` of component `comp`.
    #[inline(always)]
    pub(crate) fn set_chroma(&mut self, comp: u8, blk: u8, n: u8) {
        let i = CHROMA_STEP * (usize::from(blk / 2) + 1) + usize::from(blk % 2) + 1;
        let own = self.chroma.get_mut(usize::from(comp & 1));
        if let Some(c) = own.and_then(|c| c.get_mut(i & 15)) {
            *c = n;
        }
        self.set.1 = true;
    }

    /// Writes the macroblock's own counts to the picture's grids at `place`, where they are
    /// all 0: the luma counts if one was set, and the chroma counts likewise.
    #[inline(always)]
    pub(crate) fn store(&self, pic: &mut Current, place: Place) {
        let (luma, w4, chroma, w2) = (place.luma, place.w4, place.chroma, place.w2);
        for row in 0..if self.set.0 { 4 } else { 0 } {
            let own = self.luma.get(STEP * (row + 1) + 1..);
            let grid = pic.counts.get_mut(luma + row * w4..);
            if let Some((own, grid)) = own
                .and_then(<[u8]>::first_chunk::<4>)
                .zip(grid.and_then(<[u8]>::first_chunk_mut::<4>))
            {
                *grid = *own;
            }
        }
        if !self.set.1 {
            return;
        }
        for (own, grid) in self.chroma.iter().zip(&mut pic.chroma_counts) {
            for row in 0..2 {
                let own = own.get(CHROMA_STEP * (row + 1) + 1..);
                let grid = grid.get_mut(chroma + row * w2..);
                if let Some((own, grid)) = own
                    .and_then(<[u8]>::first_chunk::<2>)
                    .zip(grid.and_then(<[u8]>::first_chunk_mut::<2>))
                {
                    *grid = *own;
                }
            }
        }
    }
}
