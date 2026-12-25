//! What parsing a tile leaves for making its samples: each block's modes and vectors, its
//! palettes, and its transform blocks with their coefficients, in the order they were read.
//!
//! Nothing AV1 parses depends on a sample, so a tile can be read whole before any sample of it
//! is made (`painter.rs`), or a superblock at a time.

use crate::block::{Block, MAP_STRIDE};
use crate::consts::{bh4, bw4};
use crate::inter::Warp;

/// A block as the painter takes it: what `decode_block` read that its samples depend on, and
/// that isn't in the grid of [`Mi`](crate::frame::Mi)s.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Plan {
    /// `MiRow` and `MiCol`: a frame has at most 16,384 4x4 blocks each way.
    row: u16,
    col: u16,
    /// Its transform blocks on the tape: a 128x128 block has 1,024 of 4x4 a plane.
    pub(crate) transforms: u16,
    /// `MiSize`.
    size: u8,
    pub(crate) has_chroma: bool,
    pub(crate) avail_u: bool,
    pub(crate) avail_l: bool,
    pub(crate) avail_u_chroma: bool,
    pub(crate) avail_l_chroma: bool,
    pub(crate) lossless: bool,
    pub(crate) is_inter: bool,
    pub(crate) use_intrabc: bool,
    pub(crate) motion_mode: u8,
    /// Whether a fitted warp is on the tape for it.
    pub(crate) warps: bool,
    pub(crate) interintra_mode: u8,
    pub(crate) wedge_interintra: bool,
    pub(crate) wedge_index: u8,
    pub(crate) wedge_sign: bool,
    pub(crate) compound_type: u8,
    pub(crate) mask_type: bool,
    pub(crate) y_mode: u8,
    pub(crate) uv_mode: u8,
    pub(crate) angle_delta: [i8; 2],
    pub(crate) use_filter_intra: bool,
    pub(crate) filter_intra_mode: u8,
    pub(crate) cfl_alpha: [i8; 2],
    /// Whether it has a palette of luma, and one of chroma.
    pub(crate) palettes: [bool; 2],
    pub(crate) ref_frame: [i8; 2],
    /// Its quantizer index, which its levels are dequantized with.
    pub(crate) q_index: u8,
}

impl Plan {
    pub(crate) fn row(&self) -> usize {
        usize::from(self.row)
    }

    pub(crate) fn col(&self) -> usize {
        usize::from(self.col)
    }

    pub(crate) fn size(&self) -> usize {
        usize::from(self.size)
    }

    /// Its width and height in 4x4 blocks.
    pub(crate) fn w4(&self) -> usize {
        bw4(self.size())
    }

    pub(crate) fn h4(&self) -> usize {
        bh4(self.size())
    }

    /// Whether there are blocks left of and above it for a prediction of `plane`.
    pub(crate) fn avail(&self, plane: usize) -> (bool, bool) {
        if plane == 0 {
            (self.avail_l, self.avail_u)
        } else {
            (self.avail_l_chroma, self.avail_u_chroma)
        }
    }

    /// The width and height of its colour maps, for luma and for chroma: a chroma one has at
    /// least four each way, for the blocks beside it that the chroma of a block of four luma
    /// samples covers too.
    pub(crate) fn map_sizes(&self, sub: [usize; 2]) -> [[usize; 2]; 2] {
        let [w, h] = [self.w4() * 4, self.h4() * 4];
        [[w, h], [(w >> sub[0]).max(4), (h >> sub[1]).max(4)]]
    }
}

/// A transform block on the tape: its plane, where it starts in 4x4 blocks from the block's
/// first in that plane, its size, and its type and how many coefficients follow, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Transformed {
    pub(crate) plane: usize,
    pub(crate) at4: [usize; 2],
    pub(crate) tx: usize,
    pub(crate) tx_type: usize,
    /// Up to [`MOST_COEFS`], as many coefficients. Above that, the rest is how many levels
    /// there are in their place ([`Tape::levels`]).
    pub(crate) coefs: usize,
}

/// The most coefficients of a transform block.
const MOST_COEFS: usize = 1024;

/// The most levels [`Tape::levels`] takes, and the most any but a block's first may be: a word
/// holds a place in its low 10 bits, whether the level is negative, and 4 bits of it. A first
/// level that is 0 there follows in two words of its own, the low 16 bits before the others.
pub(crate) const MOST_LEVELS: usize = MOST_COEFS - 1;
pub(crate) const MOST_LEVEL: u32 = 15;

/// A level's word on the tape.
#[inline(always)]
fn level_word(place: usize, level: u32, negative: bool) -> u16 {
    (place as u32 | u32::from(negative) << 10 | level << 11) as u16
}

/// The levels of a transform block, as the tape holds them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Levels<'t> {
    /// The first one, at place 0, if it has words of its own.
    pub(crate) first: Option<(u32, bool)>,
    words: &'t [u16],
}

impl Levels<'_> {
    /// The others: the place of each, its level and whether it is negative.
    #[inline(always)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (usize, u32, bool)> {
        self.words.iter().map(|&word| {
            let negative = word >> 10 & 1 != 0;
            (usize::from(word & 0x3FF), u32::from(word >> 11), negative)
        })
    }
}

impl Transformed {
    /// The transform block in 32 bits: 2 of plane, 5 each of the places and the size, 4 of
    /// type and 11 of the coefficients, of which there are at most 1,024.
    fn word(self) -> u32 {
        let [x, y] = self.at4;
        (self.plane | x << 2 | y << 7 | self.tx << 12 | self.tx_type << 17) as u32
            | (self.coefs as u32) << 21
    }

    fn of(word: u32) -> Self {
        let bits = |from: u32, n: u32| (word >> from) as usize & ((1 << n) - 1);
        Self {
            plane: bits(0, 2),
            at4: [bits(2, 5), bits(7, 5)],
            tx: bits(12, 5),
            tx_type: bits(17, 4),
            coefs: bits(21, 11),
        }
    }
}

/// A block's palettes: the colours of Y, U and V.
pub(crate) type Palettes = [[u16; 8]; 3];

/// What was read of a tile, or of some of its superblocks.
#[derive(Debug, Default)]
pub(crate) struct Tape {
    plans: Vec<Plan>,
    /// Each transform block, then its coefficients: a place in the low 10 bits of each, and a
    /// value above.
    words: Vec<u32>,
    levels: Vec<u16>,
    palettes: Vec<Palettes>,
    /// The colour maps of the blocks with palettes, a row after another.
    maps: Vec<u8>,
    warps: Vec<Warp>,
    /// The transform blocks of the block being read, and where the last one is in `words`.
    transforms: u16,
    last: usize,
    /// Where each row of superblocks after the first starts, if they were marked: how much
    /// each list held then. A few bytes a row, which [`Tape::bytes`] leaves out.
    rows: Vec<[usize; 6]>,
}

impl Tape {
    /// Forgets what was read, keeping the room it took.
    pub(crate) fn clear(&mut self) {
        self.plans.clear();
        self.words.clear();
        self.levels.clear();
        self.palettes.clear();
        self.maps.clear();
        self.warps.clear();
        self.rows.clear();
    }

    /// Marks the end of a row of superblocks, which the next one starts from
    /// ([`Tape::reel_at`]).
    pub(crate) fn end_row(&mut self) {
        self.rows.push([
            self.plans.len(),
            self.words.len(),
            self.levels.len(),
            self.palettes.len(),
            self.maps.len(),
            self.warps.len(),
        ]);
    }

    /// Adds a transform block, with no coefficients yet.
    pub(crate) fn transform(&mut self, plane: usize, at4: [usize; 2], tx: usize) {
        self.last = self.words.len();
        self.transforms += 1;
        let block = Transformed {
            plane,
            at4,
            tx,
            tx_type: 0,
            coefs: 0,
        };
        self.words.push(block.word());
    }

    /// Makes the last transform block added one of `tx_type` with `coefs` coefficients, which
    /// [`Tape::coef`] adds next.
    pub(crate) fn coefs(&mut self, tx_type: usize, coefs: usize) {
        if let Some(word) = self.words.get_mut(self.last) {
            *word |= (tx_type as u32) << 17 | (coefs as u32) << 21;
        }
        self.words.reserve(coefs);
    }

    /// Adds a coefficient of the last transform block added: its place in the block
    /// (`transform::Coefs`) and its value, dequantized, of 20 bits at most with its sign.
    #[inline(always)]
    pub(crate) fn coef(&mut self, place: usize, value: i32) {
        self.words.push((value << 10) as u32 | place as u32);
    }

    /// Adds coefficients as [`Tape::coef`] does.
    #[inline(always)]
    pub(crate) fn more_coefs(&mut self, coefs: impl ExactSizeIterator<Item = (usize, i32)>) {
        let words = coefs.map(|(place, value)| (value << 10) as u32 | place as u32);
        self.words.extend(words);
    }

    /// Makes the last transform block added one of `tx_type` with `levels` levels, 1 to
    /// [`MOST_LEVELS`], to be dequantized as they are painted. [`Tape::first_level`] and
    /// [`Tape::more_levels`] add them next.
    pub(crate) fn levels(&mut self, tx_type: usize, levels: usize) {
        if let Some(word) = self.words.get_mut(self.last) {
            *word |= (tx_type as u32) << 17 | ((MOST_COEFS + levels) as u32) << 21;
        }
        self.levels.reserve(levels + 2);
    }

    /// Adds the first level of a block, if it is at place 0. It may have 20 bits.
    pub(crate) fn first_level(&mut self, level: u32, negative: bool) {
        if (1..=MOST_LEVEL).contains(&level) {
            self.levels.push(level_word(0, level, negative));
        } else {
            let words = [
                level_word(0, 0, negative),
                level as u16,
                (level >> 16) as u16,
            ];
            self.levels.extend(words);
        }
    }

    /// Adds levels, each with its place in the block (`transform::Coefs`) and whether it is
    /// negative: 1 to [`MOST_LEVEL`].
    #[inline(always)]
    pub(crate) fn more_levels(
        &mut self,
        levels: impl ExactSizeIterator<Item = (usize, u32, bool)>,
    ) {
        let words = levels.map(|(place, level, negative)| level_word(place, level, negative));
        self.levels.extend(words);
    }

    /// Adds a colour map of `w` by `h` entries, which `map` holds [`MAP_STRIDE`] a row.
    pub(crate) fn color_map(&mut self, map: &[u8], [w, h]: [usize; 2]) {
        for row in map.chunks(MAP_STRIDE).take(h) {
            self.maps.extend_from_slice(row.get(..w).unwrap_or(row));
        }
    }

    /// The bytes it holds.
    pub(crate) fn bytes(&self) -> usize {
        self.plans.capacity() * size_of::<Plan>()
            + self.words.capacity() * size_of::<u32>()
            + self.levels.capacity() * size_of::<u16>()
            + self.palettes.capacity() * size_of::<Palettes>()
            + self.maps.capacity()
            + self.warps.capacity() * size_of::<Warp>()
    }

    /// The most bytes the tapes of a frame of `blocks` 4x4 blocks, its last superblocks whole,
    /// may hold when its tiles have `data` bytes.
    ///
    /// A block of 4x4 samples has a plan and its transform blocks, one of luma and two of
    /// chroma for four such blocks; one of 8x8 may have palettes with their colour maps, or a
    /// warp, besides. A coefficient costs a bit at least, its sign, and there is one for a
    /// sample at most; it takes four bytes at most, as a first level of six is of 15 or more,
    /// which costs a bit of a suffix too. A list may have room for twice what is in it.
    pub(crate) fn most(data: usize, blocks: usize) -> usize {
        const TRANSFORMS: usize = 6;
        const SMALLEST: usize = size_of::<Plan>();
        const PALETTES: usize = size_of::<Palettes>() + 64 + 32;
        const LARGER: usize = (size_of::<Plan>() + PALETTES + size_of::<Warp>()) / 4;
        const BLOCK: usize = TRANSFORMS + if SMALLEST > LARGER { SMALLEST } else { LARGER };
        let coefs = data.saturating_mul(8).min(blocks.saturating_mul(24));
        let read = blocks
            .saturating_mul(BLOCK)
            .saturating_add(coefs.saturating_mul(4));
        // A list with anything in it has room for four entries at least.
        read.saturating_mul(2).saturating_add(4 << 10)
    }

    /// Adds `b`, whose transform blocks and colour maps were added before it.
    pub(crate) fn block(&mut self, b: &Block, warp: Option<Warp>) {
        let palettes = b.palette_size.map(|size| size > 0);
        if palettes != [false; 2] {
            self.palettes.push(b.palette);
        }
        self.warps.extend(warp);
        self.plans.push(Plan {
            row: b.row as u16,
            col: b.col as u16,
            transforms: std::mem::take(&mut self.transforms),
            size: b.size as u8,
            has_chroma: b.has_chroma,
            avail_u: b.avail_u,
            avail_l: b.avail_l,
            avail_u_chroma: b.avail_u_chroma,
            avail_l_chroma: b.avail_l_chroma,
            lossless: b.lossless,
            is_inter: b.is_inter,
            use_intrabc: b.use_intrabc,
            motion_mode: b.motion_mode,
            warps: warp.is_some(),
            interintra_mode: b.interintra_mode as u8,
            wedge_interintra: b.wedge_interintra,
            wedge_index: b.wedge_index as u8,
            wedge_sign: b.wedge_sign,
            compound_type: b.compound_type,
            mask_type: b.mask_type,
            y_mode: b.y_mode as u8,
            uv_mode: b.uv_mode as u8,
            angle_delta: [b.angle_delta_y as i8, b.angle_delta_uv as i8],
            use_filter_intra: b.use_filter_intra,
            filter_intra_mode: b.filter_intra_mode as u8,
            cfl_alpha: b.cfl_alpha.map(|a| a as i8),
            palettes,
            ref_frame: b.ref_frame,
            q_index: b.q_index,
        });
    }

    /// The tape from its start.
    pub(crate) fn reel(&self) -> Reel<'_> {
        Reel {
            plans: &self.plans,
            words: &self.words,
            levels: &self.levels,
            palettes: &self.palettes,
            maps: &self.maps,
            warps: &self.warps,
        }
    }
}

impl Tape {
    /// The tape from its row `row` of superblocks, each row before it marked as it ended
    /// ([`Tape::end_row`]); nothing, for a row never marked.
    pub(crate) fn reel_at(&self, row: usize) -> Reel<'_> {
        let Some(before) = row.checked_sub(1) else {
            return self.reel();
        };
        let Some(&[plans, words, levels, palettes, maps, warps]) = self.rows.get(before) else {
            return Reel::default();
        };
        fn from<T>(list: &[T], at: usize) -> &[T] {
            list.get(at..).unwrap_or_default()
        }
        Reel {
            plans: from(&self.plans, plans),
            words: from(&self.words, words),
            levels: from(&self.levels, levels),
            palettes: from(&self.palettes, palettes),
            maps: from(&self.maps, maps),
            warps: from(&self.warps, warps),
        }
    }
}

/// What is left of a tape being painted from.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Reel<'t> {
    plans: &'t [Plan],
    words: &'t [u32],
    levels: &'t [u16],
    palettes: &'t [Palettes],
    maps: &'t [u8],
    warps: &'t [Warp],
}

/// Takes the first `n` of `rest`, or as many as there are.
fn take<'t, T>(rest: &mut &'t [T], n: usize) -> &'t [T] {
    let (first, left) = rest.split_at(n.min(rest.len()));
    *rest = left;
    first
}

impl<'t> Reel<'t> {
    /// The next block, if it lies in the superblock of `sb4` 4x4 blocks each way at (`row`,
    /// `col`).
    pub(crate) fn block(&mut self, row: usize, col: usize, sb4: usize) -> Option<&'t Plan> {
        let (plan, rest) = self.plans.split_first()?;
        if plan.row() >= row + sb4 || plan.col() >= col + sb4 || plan.row() < row {
            return None;
        }
        self.plans = rest;
        Some(plan)
    }

    /// The next transform block of the block taken last, and its coefficients.
    #[inline]
    pub(crate) fn transform(&mut self) -> Option<(Transformed, &'t [u32])> {
        let (&word, rest) = self.words.split_first()?;
        self.words = rest;
        let block = Transformed::of(word);
        let here = if block.coefs > MOST_COEFS {
            0
        } else {
            block.coefs
        };
        let coefs = take(&mut self.words, here);
        Some((block, coefs))
    }

    /// The levels of `block`, the transform block taken last, if it has levels.
    #[inline]
    pub(crate) fn levels(&mut self, block: &Transformed) -> Option<Levels<'t>> {
        let n = block.coefs.checked_sub(MOST_COEFS).filter(|&n| n > 0)?;
        let first = match *self.levels {
            [word, low, high, ..] if word >> 11 == 0 => {
                take(&mut self.levels, 3);
                let level = u32::from(low) | u32::from(high) << 16;
                Some((level, word >> 10 & 1 != 0))
            }
            _ => None,
        };
        let words = take(&mut self.levels, n - usize::from(first.is_some()));
        Some(Levels { first, words })
    }

    /// The palettes of the block taken last, if it has any.
    pub(crate) fn palettes(&mut self) -> Palettes {
        take(&mut self.palettes, 1)
            .first()
            .copied()
            .unwrap_or_default()
    }

    /// The next colour map, of `w` by `h` entries.
    pub(crate) fn color_map(&mut self, [w, h]: [usize; 2]) -> &'t [u8] {
        take(&mut self.maps, w * h)
    }

    /// The warp of the block taken last, if one was fitted to it.
    pub(crate) fn warp(&mut self) -> Option<Warp> {
        take(&mut self.warps, 1).first().copied()
    }
}

#[cfg(test)]
mod tests;
