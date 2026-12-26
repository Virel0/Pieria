//! Reconstructing a macroblock (ITU-T H.264, 8.3 and 8.5): its intra prediction or the inter
//! prediction already formed, plus its residual, scaled and transformed.

use crate::inter;
use crate::intra::{self, At, Edges};
use crate::mbtype::{MbType, Shape};
use crate::picture::{Current, Layout, within};
use crate::sample::{Kept, Sample};
use crate::slice::Slice;
use crate::tables::{BLOCK_XY, chroma_qp_at};
use crate::transform::{add_4x4, add_8x8, add_dc_4x4, chroma_dc_of, luma_dc_of};

/// A macroblock's coefficients in raster order, all zero between macroblocks.
#[derive(Debug, Clone)]
pub(crate) struct Coeffs {
    /// 4x4 luma blocks by `luma4x4BlkIdx`.
    pub(crate) luma: [[i32; 16]; 16],
    /// 8x8 luma blocks by `luma8x8BlkIdx`.
    pub(crate) luma8: [[i32; 64]; 4],
    /// Intra_16x16's DC terms, by the raster position of their blocks.
    pub(crate) dc: [i32; 16],
    pub(crate) dc_coded: bool,
    /// Each chroma component's DC terms, by the raster position of their blocks.
    pub(crate) chroma_dc: [[i32; 4]; 2],
    /// Bit 0 for Cb's DC, bit 1 for Cr's.
    pub(crate) chroma_dc_coded: u8,
    /// Each chroma component's 4x4 blocks.
    pub(crate) chroma: [[[i32; 16]; 4]; 2],
    /// Each component's AC blocks with coefficients, a bit each.
    pub(crate) chroma_coded: [u8; 2],
    /// The luma 4x4 blocks with coefficients, by `luma4x4BlkIdx`; all four of an 8x8 block.
    pub(crate) coded: u16,
}

impl Default for Coeffs {
    fn default() -> Self {
        Self {
            luma: [[0; 16]; 16],
            luma8: [[0; 64]; 4],
            dc: [0; 16],
            dc_coded: false,
            chroma_dc: [[0; 4]; 2],
            chroma_dc_coded: 0,
            chroma: [[[0; 16]; 4]; 2],
            chroma_coded: [0; 2],
            coded: 0,
        }
    }
}

impl Coeffs {
    /// The luma blocks with coefficients as the deblocking filter takes them: bit `4 * y + x`.
    pub(crate) fn nonzero(&self) -> u16 {
        // In each half of the macroblock, blocks 2 and 3 lie a row below 0 and 1, and blocks 4
        // and 5 right of them; the others are where their number says.
        let c = self.coded;
        c & 0xC3C3 | (c & 0x0C0C) << 2 | (c & 0x3030) >> 2
    }

    /// Whether every level and flag is zero, as between macroblocks.
    pub(crate) fn is_clear(&self) -> bool {
        let zero = |b: &[i32]| b.iter().all(|&v| v == 0);
        self.luma.iter().all(|b| zero(b))
            && self.luma8.iter().all(|b| zero(b))
            && zero(&self.dc)
            && self.chroma_dc.iter().all(|b| zero(b))
            && self.chroma.iter().flatten().all(|b| zero(b))
            && !self.dc_coded
            && self.chroma_dc_coded == 0
            && self.chroma_coded == [0; 2]
            && self.coded == 0
    }

    /// Whether a macroblock coded anything: any block, or any DC terms.
    fn any(&self) -> bool {
        self.dc_coded || self.chroma_dc_coded != 0 || self.coded != 0 || self.chroma_coded != [0; 2]
    }

    /// Clears what a macroblock left, whose luma blocks were 8x8 if `t8` and 4x4 if not: the
    /// blocks of the other size were never written.
    fn clear(&mut self, t8: bool) {
        // A macroblock with nothing coded wrote nothing.
        if !self.any() {
            debug_assert!(self.is_clear(), "levels with nothing said to be coded");
            return;
        }
        if t8 {
            for (b8, b) in self.luma8.iter_mut().enumerate() {
                if self.coded & (0xF << (4 * b8)) != 0 {
                    b.fill(0);
                }
            }
        } else {
            for blk in ones(self.coded) {
                if let Some(b) = self.luma.get_mut(blk) {
                    b.fill(0);
                }
            }
        }
        self.dc.fill(0);
        self.chroma_dc = [[0; 4]; 2];
        for (comp, blocks) in self.chroma.iter_mut().enumerate() {
            let coded = self.chroma_coded.get(comp).copied().unwrap_or(0);
            for blk in ones(u16::from(coded)) {
                if let Some(b) = blocks.get_mut(blk) {
                    b.fill(0);
                }
            }
        }
        self.dc_coded = false;
        self.chroma_dc_coded = 0;
        self.chroma_coded = [0; 2];
        self.coded = 0;
    }
}

/// The places of the ones of `bits`, from the lowest up.
#[inline(always)]
fn ones(mut bits: u16) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let place = bits.trailing_zeros() as usize;
        bits &= bits.checked_sub(1)?;
        Some(place)
    })
}

/// The luma plane of a picture of layout `L`.
#[inline(always)]
fn luma_of<L: Layout>(pic: &mut Current) -> &mut [L::S] {
    let [y, ..] = L::S::planes_mut(&mut pic.planes);
    y
}

/// Where a macroblock's luma block at 4x4 position (`bx`, `by`) starts in the luma plane, and
/// the distance between its lines, given where the macroblock's first sample is and its line
/// distance (`origin`, from [`Current::place`]).
fn luma_at((offset, stride): (usize, usize), bx: usize, by: usize) -> At {
    At {
        offset: offset + 4 * by * stride + 4 * bx,
        stride,
    }
}

/// Which samples around the block of `w` 4x4 blocks across at (`x`, `y`) of the picture's grid,
/// the `before`-th of macroblock `mb`, intra prediction may use: those decoded in the slice,
/// and under constrained intra prediction only those of intra macroblocks.
fn edges<L: Layout>(
    s: &Slice<'_>,
    pic: &Current,
    mb: usize,
    (x, y, w): (usize, usize, usize),
    before: u8,
) -> Edges {
    let (x, y, w) = (x as isize, y as isize, w as isize);
    let usable = |n: usize| !s.constrained_intra || n == mb || pic.mb(n).kind.intra();
    // A block of this macroblock is there if it comes before this one; only one of another
    // macroblock is searched for.
    let first = ((x & !3) as usize, (y & !3) as usize);
    let searched = |nx, ny| {
        pic.block::<L>(nx, ny, mb, before, s.num)
            .is_some_and(|(n, _)| usable(n))
    };
    // (In an MBAFF frame, where a search is a call; in raster order the search is as short.)
    let inside = |nx, ny| within(first, nx, ny, before).filter(|_| L::PAIRS);
    let there = |nx, ny| {
        let found = inside(nx, ny).unwrap_or_else(|| searched(nx, ny));
        debug_assert_eq!(
            found,
            searched(nx, ny),
            "block ({nx}, {ny}) from block {before}"
        );
        found
    };
    let left = if L::PAIRS && x % 4 == 0 {
        left_in_pairs(s, pic, (mb, first), (y, w))
    } else {
        there(x - 1, y)
    };
    // The block above a block in the macroblock's first row, in an MBAFF frame: from the
    // macroblock's side, as the contexts find it.
    let top = if L::PAIRS && y % 4 == 0 {
        let at = crate::layer::Here {
            mb,
            slice: s.num,
            intra: true,
            first,
        };
        let above = pic.above_block::<L>(at, (x % 4) as usize);
        let found = above.is_some_and(|(n, ..)| usable(n));
        debug_assert_eq!(found, searched(x, y - 1), "above block {before}");
        found
    } else {
        there(x, y - 1)
    };
    Edges {
        left,
        top,
        top_right: there(x + w, y - 1),
        top_left: inside(x - 1, y - 1).unwrap_or_else(|| {
            pic.corner::<L>(x - 1, y - 1, mb, before, s.num)
                .is_some_and(|(n, ..)| usable(n))
        }),
    }
}

/// [`edges`] of the block of `w` 4x4 blocks across at (`bx`, `by`) of a macroblock in raster
/// order, its `before`-th, from the macroblock's own (`around`, [`edges`] of all of it): the
/// samples a block inside predicts from are its macroblock's, there once the blocks before it
/// are decoded, and those of a block at its side are the macroblock's own neighbours', so one
/// search a macroblock serves its blocks.
#[inline(always)]
fn edges_within(around: Edges, (bx, by, w): (usize, usize, usize), before: u8) -> Edges {
    let top_right = match by.checked_sub(1) {
        None if bx + w < 4 => around.top,
        None => around.top_right,
        // Right of the macroblock nothing is decoded yet.
        Some(_) if bx + w >= 4 => false,
        Some(above) => crate::tables::BLOCK_INDEX
            .get(above * 4 + bx + w)
            .is_some_and(|&index| index < before),
    };
    Edges {
        left: bx != 0 || around.left,
        top: by != 0 || around.top,
        top_right,
        top_left: match (bx != 0, by != 0) {
            (true, true) => true,
            (false, true) => around.left,
            (true, false) => around.top,
            (false, false) => around.top_left,
        },
    }
}

/// [`edges`] of a block of macroblock `mb`, whose first 4x4 block is (`mx`, `my`) of the grid:
/// from the macroblock's own (`around`) in raster order, searched for in an MBAFF frame.
#[inline(always)]
fn edges_of<L: Layout>(
    s: &Slice<'_>,
    pic: &Current,
    (mb, mx, my): (usize, usize, usize),
    around: Option<Edges>,
    (bx, by, w): (usize, usize, usize),
    before: u8,
) -> Edges {
    let searched = || edges::<L>(s, pic, mb, (mx + bx, my + by, w), before);
    let Some(around) = around else {
        return searched();
    };
    let found = edges_within(around, (bx, by, w), before);
    debug_assert_eq!(found, searched(), "block {before} of macroblock {mb}");
    found
}

/// Whether the samples left of the block of `w` 4x4 blocks down at grid row `y` of macroblock
/// `mb`, on the left of an MBAFF frame's macroblock, are there for intra prediction: a frame
/// macroblock's may come from both macroblocks of a field pair, and a field macroblock's from
/// both of a frame pair, so each line asks.
#[inline(never)]
fn left_in_pairs(
    s: &Slice<'_>,
    pic: &Current,
    (mb, origin): (usize, (usize, usize)),
    (y, w): (isize, isize),
) -> bool {
    let first = 4 * (y % 4);
    let lines = first..first + 4 * w;
    let each =
        || crate::neighbours::left_usable(pic, mb, lines, (16, 16), (s.num, s.constrained_intra));
    if s.constrained_intra {
        return each();
    }
    // Without constrained intra prediction every line left of a macroblock is there or none
    // is (`left_usable`), and the block left of its first row says which: an answer the
    // macroblock keeps, where each block's asking found it again.
    let at = crate::layer::Here {
        mb,
        slice: s.num,
        intra: true,
        first: origin,
    };
    let there = pic.left_block::<crate::picture::Pairs>(at, 0).is_some();
    debug_assert_eq!(there, each(), "left of macroblock {mb}");
    there
}

/// Reconstructs macroblock `mb` of type `ty` from its coefficients `c`, then clears them. The
/// QPs here are `QP'Y` and `QP'C`, with `QpBdOffset` added (7.4.5, 8.5.8), which scaling takes.
pub(crate) fn macroblock<L: Layout>(
    s: &Slice<'_>,
    pic: &mut Current,
    mb: usize,
    (ty, shape): (MbType, Option<Shape>),
    c: &mut Coeffs,
) {
    let t8 = pic.mb(mb).transform_8x8;
    let qp = u8::try_from(s.qp + L::S::QP_BD_OFFSET).unwrap_or(0);
    match ty {
        MbType::INxN if t8 => intra_8x8::<L>(s, pic, mb, c),
        MbType::INxN => intra_4x4::<L>(s, pic, mb, c),
        MbType::I16x16 { mode, .. } => intra_16x16::<L>(s, pic, mb, mode, qp, c),
        _ => {
            inter::predict::<L::S>(s, pic, mb, shape);
            luma_residual::<L>(pic, mb, t8, c);
        }
    }
    chroma::<L>(s, pic, mb, ty.intra(), qp, c);
    c.clear(t8);
}

/// Intra_4x4: each block predicted from the ones before it, then its residual added.
fn intra_4x4<L: Layout>(s: &Slice<'_>, pic: &mut Current, mb: usize, c: &mut Coeffs) {
    let origin = pic.held_in::<L>(mb, pic.planes.width, 16);
    let (mx, my) = pic.first_block(mb);
    let around = (!L::PAIRS).then(|| edges::<L>(s, pic, mb, (mx, my, 4), 0));
    for (blk, &(bx, by)) in BLOCK_XY.iter().enumerate() {
        let (bx, by) = (usize::from(bx), usize::from(by));
        let edges = edges_of::<L>(s, pic, (mb, mx, my), around, (bx, by, 1), blk as u8);
        let mode = pic
            .modes
            .get((my + by) * pic.w4() + mx + bx)
            .copied()
            .unwrap_or(2);
        let at = luma_at(origin, bx, by);
        intra::predict_4x4(luma_of::<L>(pic), at, mode, edges);
        if c.coded & (1 << blk) != 0
            && let Some(block) = c.luma.get(blk)
        {
            add_4x4(block, luma_of::<L>(pic), at.offset, at.stride);
        }
    }
}

/// Intra_8x8: each 8x8 block predicted, then its residual added.
fn intra_8x8<L: Layout>(s: &Slice<'_>, pic: &mut Current, mb: usize, c: &mut Coeffs) {
    let origin = pic.held_in::<L>(mb, pic.planes.width, 16);
    let (mx, my) = pic.first_block(mb);
    let around = (!L::PAIRS).then(|| edges::<L>(s, pic, mb, (mx, my, 4), 0));
    for b8 in 0..4 {
        let (bx, by) = (2 * (b8 % 2), 2 * (b8 / 2));
        let edges = edges_of::<L>(s, pic, (mb, mx, my), around, (bx, by, 2), (4 * b8) as u8);
        let mode = pic
            .modes
            .get((my + by) * pic.w4() + mx + bx)
            .copied()
            .unwrap_or(2);
        let at = luma_at(origin, bx, by);
        intra::predict_8x8(luma_of::<L>(pic), at, mode, edges);
        if c.coded & (0xF << (4 * b8)) != 0
            && let Some(block) = c.luma8.get(b8)
        {
            add_8x8(block, luma_of::<L>(pic), at.offset, at.stride);
        }
    }
}

/// Intra_16x16: the whole macroblock predicted, then the DC terms and each block's residual.
fn intra_16x16<L: Layout>(
    s: &Slice<'_>,
    pic: &mut Current,
    mb: usize,
    mode: u8,
    qp: u8,
    c: &mut Coeffs,
) {
    let origin = pic.held_in::<L>(mb, pic.planes.width, 16);
    let (mx, my) = pic.first_block(mb);
    let edges = edges::<L>(s, pic, mb, (mx, my, 4), 0);
    let at = luma_at(origin, 0, 0);
    intra::predict_square::<16>(luma_of::<L>(pic), at, mode, edges);
    let scale = s.scales.s4.first().and_then(|l| l.get(usize::from(qp % 6)));
    let Some(scale) = scale else { return };
    if c.dc_coded {
        luma_dc_of::<L::S>(&mut c.dc, scale.first().copied().unwrap_or(0), qp);
    }
    for (blk, &(bx, by)) in BLOCK_XY.iter().enumerate() {
        let (bx, by) = (usize::from(bx), usize::from(by));
        let dc = c.dc.get(4 * by + bx).copied().unwrap_or(0);
        let at = luma_at(origin, bx, by);
        let Some(block) = c.luma.get_mut(blk) else {
            continue;
        };
        if c.coded & (1 << blk) != 0 {
            block[0] = dc;
            add_4x4(block, luma_of::<L>(pic), at.offset, at.stride);
        } else if dc != 0 {
            add_dc_4x4(dc, luma_of::<L>(pic), at.offset, at.stride);
        }
    }
}

/// An inter macroblock's luma residual: 4x4 or 8x8 blocks, `t8` for 8x8.
fn luma_residual<L: Layout>(pic: &mut Current, mb: usize, t8: bool, c: &mut Coeffs) {
    if c.coded == 0 {
        return;
    }
    let origin = pic.held_in::<L>(mb, pic.planes.width, 16);
    if t8 {
        for b8 in 0..4 {
            let (bx, by) = (2 * (b8 % 2), 2 * (b8 / 2));
            let at = luma_at(origin, bx, by);
            if c.coded & (0xF << (4 * b8)) != 0
                && let Some(block) = c.luma8.get(b8)
            {
                add_8x8(block, luma_of::<L>(pic), at.offset, at.stride);
            }
        }
        return;
    }
    for blk in ones(c.coded) {
        if let (Some(block), Some(&(bx, by))) = (c.luma.get(blk), BLOCK_XY.get(blk)) {
            let at = luma_at(origin, usize::from(bx), usize::from(by));
            add_4x4(block, luma_of::<L>(pic), at.offset, at.stride);
        }
    }
}

/// Both chroma components: predicted if the macroblock is intra, then their residual.
fn chroma<L: Layout>(
    s: &Slice<'_>,
    pic: &mut Current,
    mb: usize,
    intra: bool,
    qp: u8,
    c: &mut Coeffs,
) {
    if !intra && c.chroma_dc_coded == 0 && c.chroma_coded == [0; 2] {
        return;
    }
    // Only an intra macroblock's prediction asks what is around it.
    let edges = if intra {
        let (mx, my) = pic.first_block(mb);
        edges::<L>(s, pic, mb, (mx, my, 4), 0)
    } else {
        Edges::default()
    };
    let (offset, stride) = pic.held_in::<L>(mb, pic.planes.width / 2, 8);
    let at = At { offset, stride };
    let mode = pic.mb(mb).chroma_mode;
    // Chroma DC predicts each 4x4 block from the samples next to it (8.3.4.1 to 8.3.4.3): in
    // an MBAFF frame under constrained intra prediction, the left samples of the top and
    // bottom four lines may come from an intra and an inter macroblock.
    let rows = (L::PAIRS && intra && mode == 0 && s.constrained_intra).then(|| {
        [0..4, 4..8]
            .map(|lines| crate::neighbours::left_usable(pic, mb, lines, (8, 8), (s.num, true)))
    });
    for comp in 0..2 {
        let [_, cb, cr] = L::S::planes_mut(&mut pic.planes);
        let plane = if comp == 0 { cb } else { cr };
        match rows {
            Some(left) if intra => intra::predict_chroma_dc(plane, at, edges, left),
            None if intra => intra::predict_square::<8>(plane, at, mode, edges),
            _ => {}
        }
        let offset = s.chroma_offsets.get(comp).copied().unwrap_or(0);
        let qpc = chroma_qp_at::<L::S>(qp, offset);
        let list = if intra { 1 + comp } else { 4 + comp };
        let Some(scale) = s
            .scales
            .s4
            .get(list)
            .and_then(|l| l.get(usize::from(qpc % 6)))
        else {
            continue;
        };
        let (Some(dc), Some(blocks)) = (c.chroma_dc.get_mut(comp), c.chroma.get_mut(comp)) else {
            continue;
        };
        if c.chroma_dc_coded & (1 << comp) != 0 {
            chroma_dc_of::<L::S>(dc, scale.first().copied().unwrap_or(0), qpc);
        }
        let coded = c.chroma_coded.get(comp).copied().unwrap_or(0);
        for (blk, (block, &dc)) in blocks.iter_mut().zip(dc.iter()).enumerate() {
            let at = offset_of(at, blk);
            if coded & (1 << blk) != 0 {
                block[0] = dc;
                add_4x4(block, plane, at, stride);
            } else if dc != 0 {
                add_dc_4x4(dc, plane, at, stride);
            }
        }
    }
}

/// Where chroma 4x4 block `blk` of the 8x8 block at `at` starts.
fn offset_of(at: At, blk: usize) -> usize {
    at.offset + 4 * (blk % 2) + 4 * (blk / 2) * at.stride
}

/// Writes an I_PCM macroblock's samples: 256 luma, then 64 Cb and 64 Cr, each in raster order.
pub(crate) fn pcm<L: Layout>(pic: &mut Current, mb: usize, samples: &[L::S; 384]) {
    let (luma, chroma) = samples.split_at(256);
    let (cb, cr) = chroma.split_at(64);
    let w = pic.planes.width;
    let (first, stride) = pic.held_in::<L>(mb, w, 16);
    for (row, line) in luma.as_chunks::<16>().0.iter().enumerate() {
        let at = first + row * stride;
        if let Some(dst) = luma_of::<L>(pic).get_mut(at..at + 16) {
            dst.copy_from_slice(line);
        }
    }
    let (first, stride) = pic.held_in::<L>(mb, w / 2, 8);
    let [_, to_cb, to_cr] = L::S::planes_mut(&mut pic.planes);
    for (plane, data) in [(to_cb, cb), (to_cr, cr)] {
        for (row, line) in data.as_chunks::<8>().0.iter().enumerate() {
            let at = first + row * stride;
            if let Some(dst) = plane.get_mut(at..at + 8) {
                dst.copy_from_slice(line);
            }
        }
    }
}
