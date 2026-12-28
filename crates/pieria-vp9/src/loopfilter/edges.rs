//! Which edges of a superblock are filtered and how (8.8.2, 8.8.3): found a block of the frame at a
//! time, not an edge at a time, as the edges of a block lie the same way in each of its
//! rows. A row of eight blocks of 8 by 8 samples is a number of eight bytes, the leftmost
//! block's the lowest.

use crate::grid::Mi;
use crate::tables::sizes as t;
use crate::tile::tokens::uv_tx_size;
use crate::util::{at, idx};

/// The edges of a plane of a superblock, by row of blocks of 8 by 8 samples of the plane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Edges {
    /// The level of each block; 0 where it isn't filtered.
    pub(super) level: [u64; 8],
    /// How far the filter of each block's edges reaches ([`Side::reach`](super::bytes::Side)):
    /// for the vertical ones and the horizontal ones, that at its start and that within it.
    pub(super) reach: [[[u64; 8]; 2]; 2],
}

/// A byte of 1 for each block of a row.
const EACH: u64 = 0x0101_0101_0101_0101;

/// How far the filters reach at the edges of transform blocks of each size, along a
/// superblock: transforms of 4 by 4 samples are filtered with 8 samples each 32 samples.
const REACHES: [u64; 4] = [
    0x0101_0102_0101_0102,
    0x0202_0202_0202_0202,
    0x0003_0003_0003_0003,
    0x0000_0003_0000_0003,
];

/// The bytes of the `n` blocks from `from`.
#[inline(always)]
fn bytes(from: usize, n: usize) -> u64 {
    let all = if n < 8 { (1 << (8 * n)) - 1 } else { u64::MAX };
    all << (8 * (from & 7))
}

/// A block of the frame, or the part of one a plane has, in blocks of 8 by 8 samples.
#[derive(Clone, Copy)]
struct Part {
    /// Where it starts in the superblock, across and down.
    at: [usize; 2],
    size: [usize; 2],
    tx: u8,
    level: u8,
    /// Whether its transforms' edges are filtered: it has a residual.
    coded: bool,
}

impl Edges {
    /// Adds the edges of `p`, of which the first `held` rows and columns of the superblock are
    /// in the frame.
    #[inline(always)]
    fn add(&mut self, p: Part, held: [usize; 2]) {
        let ([x, y], [w, h]) = (p.at, p.size);
        let across = bytes(x, w) & bytes(0, held[0]);
        let reaches = at(&REACHES, usize::from(p.tx));
        // The edges down the block: all its transforms', or its own first alone.
        let vertical = reaches & across & if p.coded { u64::MAX } else { bytes(x, 1) };
        let within = if p.coded && p.tx == 0 {
            across & EACH
        } else {
            0
        };
        let level = across & (EACH * u64::from(p.level));
        let [[down, down_within], [along, along_within]] = &mut self.reach;
        let rows = self.level.iter_mut().zip(down).zip(down_within);
        let rows = rows.zip(along.iter_mut().zip(along_within));
        for (cy, (((lvl, down), down_within), (along, along_within))) in
            rows.enumerate().take(held[1]).skip(y).take(h)
        {
            *lvl |= level;
            *down |= vertical;
            *down_within |= within;
            if p.coded || cy == y {
                *along |= across & (EACH * ((reaches >> (8 * cy)) & 0xFF));
            }
            *along_within |= within;
        }
    }

    /// The edges of the luma plane and of the chroma planes, subsampled both ways, of the
    /// superblock at (`row`, `col`) of a frame of `rows` by `cols` blocks, whose blocks are
    /// `cells`, by row.
    pub(super) fn of(
        cells: &[&[Mi]; 8],
        [row, col]: [usize; 2],
        [rows, cols]: [usize; 2],
    ) -> [Self; 2] {
        let [mut luma, mut chroma] = [Self::default(); 2];
        let held = [cols - col, rows - row].map(|n| n.min(8));
        let half = held.map(|n| n.div_ceil(2));
        for (cy, cells) in cells.iter().enumerate() {
            let mut cx = 0;
            while let Some(mi) = cells.get(cx).filter(|_| cx < 8) {
                let block = usize::from(mi.size);
                let size = [
                    idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, block).max(1),
                    idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, block).max(1),
                ];
                // A block starts at a multiple of its size: here or in a row above.
                if mi.level > 0 && cy & (size[1] - 1) == 0 {
                    let coded = !mi.is_inter() || !mi.skip;
                    let part = Part {
                        at: [cx, cy],
                        size,
                        tx: mi.tx_size,
                        level: mi.level,
                        coded,
                    };
                    luma.add(part, held);
                    // Of blocks less than 16 samples wide or high, chroma takes the first of
                    // each two.
                    if (cx | cy) & 1 == 0 {
                        let part = Part {
                            at: [cx / 2, cy / 2],
                            size: size.map(|s| s.div_ceil(2)),
                            tx: uv_tx_size(block, mi.tx_size, [1, 1]),
                            ..part
                        };
                        chroma.add(part, half);
                    }
                }
                cx += size[0];
            }
        }
        chroma.end_in_half([row, col], [rows, cols]);
        for edges in [&mut luma, &mut chroma] {
            // The frame's own edges aren't filtered.
            let [[down, _], [along, _]] = &mut edges.reach;
            if col == 0 {
                down.iter_mut().for_each(|down| *down &= !0xFF);
            }
            if row == 0 {
                along[0] = 0;
            }
        }
        [luma, chroma]
    }

    /// Takes out of a chroma plane's edges what the frame doesn't have where its last column or
    /// row of 8 by 8 blocks is only half of a chroma block: the edges within the block, and
    /// the widest filter at its start.
    #[inline(always)]
    fn end_in_half(&mut self, [row, col]: [usize; 2], [rows, cols]: [usize; 2]) {
        let [[down, down_within], [along, along_within]] = &mut self.reach;
        let narrower = |reaches: u64| reaches - ((reaches >> 1) & reaches & EACH);
        if cols % 2 == 1 && cols - col <= 8 {
            let last = bytes((cols - col) / 2, 1);
            for down in down {
                *down = (*down & !last) | (narrower(*down) & last);
            }
            for within in down_within.iter_mut().chain(along_within.iter_mut()) {
                *within &= !last;
            }
        }
        if rows % 2 == 1 && rows - row <= 8 {
            let last = (rows - row) / 2;
            if let (Some(along), Some(within)) = (along.get_mut(last), along_within.get_mut(last)) {
                *along = narrower(*along);
                *within = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests;
