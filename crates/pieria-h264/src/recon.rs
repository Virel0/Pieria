//! Reconstructing a macroblock (ITU-T H.264, 8.3 and 8.5): its intra prediction or the inter
//! prediction already formed, plus its residual, scaled and transformed.

use crate::inter;
use crate::intra::{self, At, Edges};
use crate::mbtype::MbType;
use crate::picture::{Current, Layout};
use crate::slice::Slice;
use crate::tables::{BLOCK_XY, chroma_qp};
use crate::transform::{add_4x4, add_8x8, add_dc_4x4, chroma_dc, luma_dc, scale_4x4, scale_8x8};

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
        let mut out = 0;
        for (blk, &(x, y)) in BLOCK_XY.iter().enumerate() {
            if self.coded & (1 << blk) != 0 {
                out |= 1 << (4 * y + x);
            }
        }
        out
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

    /// Clears what a macroblock left.
    fn clear(&mut self) {
        for (blk, b) in self.luma.iter_mut().enumerate() {
            if self.coded & (1 << blk) != 0 {
                b.fill(0);
            }
        }
        for (b8, b) in self.luma8.iter_mut().enumerate() {
            if self.coded & (0xF << (4 * b8)) != 0 {
                b.fill(0);
            }
        }
        self.dc.fill(0);
        self.chroma_dc = [[0; 4]; 2];
        for (comp, blocks) in self.chroma.iter_mut().enumerate() {
            let coded = self.chroma_coded.get(comp).copied().unwrap_or(0);
            for (blk, b) in blocks.iter_mut().enumerate() {
                if coded & (1 << blk) != 0 {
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
    let there = |nx, ny| {
        pic.block::<L>(nx, ny, mb, before, s.num)
            .is_some_and(|(n, _)| usable(n))
    };
    let left = if L::PAIRS && x % 4 == 0 {
        left_in_pairs(s, pic, mb, (y, w))
    } else {
        there(x - 1, y)
    };
    Edges {
        left,
        top: there(x, y - 1),
        top_right: there(x + w, y - 1),
        top_left: pic
            .corner::<L>(x - 1, y - 1, mb, before, s.num)
            .is_some_and(|(n, ..)| usable(n)),
    }
}

/// Whether the samples left of the block of `w` 4x4 blocks down at grid row `y` of macroblock
/// `mb`, on the left of an MBAFF frame's macroblock, are there for intra prediction: a frame
/// macroblock's may come from both macroblocks of a field pair, and a field macroblock's from
/// both of a frame pair, so each line asks.
#[inline(never)]
fn left_in_pairs(s: &Slice<'_>, pic: &Current, mb: usize, (y, w): (isize, isize)) -> bool {
    let first = 4 * (y % 4);
    let lines = first..first + 4 * w;
    crate::neighbours::left_usable(pic, mb, lines, (16, 16), (s.num, s.constrained_intra))
}

/// Reconstructs macroblock `mb` of type `ty` from its coefficients `c`, then clears them.
pub(crate) fn macroblock<L: Layout>(
    s: &Slice<'_>,
    pic: &mut Current,
    mb: usize,
    ty: MbType,
    c: &mut Coeffs,
) {
    let t8 = pic.mb(mb).transform_8x8;
    let qp = u8::try_from(s.qp).unwrap_or(0);
    match ty {
        MbType::INxN if t8 => intra_8x8::<L>(s, pic, mb, qp, c),
        MbType::INxN => intra_4x4::<L>(s, pic, mb, qp, c),
        MbType::I16x16 { mode, .. } => intra_16x16::<L>(s, pic, mb, mode, qp, c),
        _ => {
            inter::predict(s, pic, mb);
            luma_residual::<L>(s, pic, mb, (qp, t8, false), c);
        }
    }
    chroma::<L>(s, pic, mb, ty.intra(), qp, c);
    c.clear();
}

/// Intra_4x4: each block predicted from the ones before it, then its residual added.
fn intra_4x4<L: Layout>(s: &Slice<'_>, pic: &mut Current, mb: usize, qp: u8, c: &mut Coeffs) {
    let origin = pic.place_in::<L>(mb, pic.planes.width, 16);
    let (mx, my) = ((mb % pic.mbs_x) * 4, (mb / pic.mbs_x) * 4);
    let scale = s.scales.s4.first().and_then(|l| l.get(usize::from(qp % 6)));
    for (blk, &(bx, by)) in BLOCK_XY.iter().enumerate() {
        let (bx, by) = (usize::from(bx), usize::from(by));
        let edges = edges::<L>(s, pic, mb, (mx + bx, my + by, 1), blk as u8);
        let mode = pic
            .modes
            .get((my + by) * pic.w4() + mx + bx)
            .copied()
            .unwrap_or(2);
        let at = luma_at(origin, bx, by);
        intra::predict_4x4(&mut pic.planes.y, at, mode, edges);
        if c.coded & (1 << blk) != 0
            && let (Some(block), Some(scale)) = (c.luma.get_mut(blk), scale)
        {
            scale_4x4(block, scale, qp, false);
            add_4x4(block, &mut pic.planes.y, at.offset, at.stride);
        }
    }
}

/// Intra_8x8: each 8x8 block predicted, then its residual added.
fn intra_8x8<L: Layout>(s: &Slice<'_>, pic: &mut Current, mb: usize, qp: u8, c: &mut Coeffs) {
    let origin = pic.place_in::<L>(mb, pic.planes.width, 16);
    let (mx, my) = ((mb % pic.mbs_x) * 4, (mb / pic.mbs_x) * 4);
    let scale = s.scales.s8.first().and_then(|l| l.get(usize::from(qp % 6)));
    for b8 in 0..4 {
        let (bx, by) = (2 * (b8 % 2), 2 * (b8 / 2));
        let edges = edges::<L>(s, pic, mb, (mx + bx, my + by, 2), (4 * b8) as u8);
        let mode = pic
            .modes
            .get((my + by) * pic.w4() + mx + bx)
            .copied()
            .unwrap_or(2);
        let at = luma_at(origin, bx, by);
        intra::predict_8x8(&mut pic.planes.y, at, mode, edges);
        if c.coded & (0xF << (4 * b8)) != 0
            && let (Some(block), Some(scale)) = (c.luma8.get_mut(b8), scale)
        {
            scale_8x8(block, scale, qp);
            add_8x8(block, &mut pic.planes.y, at.offset, at.stride);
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
    let origin = pic.place_in::<L>(mb, pic.planes.width, 16);
    let (mx, my) = ((mb % pic.mbs_x) * 4, (mb / pic.mbs_x) * 4);
    let edges = edges::<L>(s, pic, mb, (mx, my, 4), 0);
    let at = luma_at(origin, 0, 0);
    intra::predict_square::<16>(&mut pic.planes.y, at, mode, edges);
    let scale = s.scales.s4.first().and_then(|l| l.get(usize::from(qp % 6)));
    let Some(scale) = scale else { return };
    if c.dc_coded {
        luma_dc(&mut c.dc, scale.first().copied().unwrap_or(0), qp);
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
            scale_4x4(block, scale, qp, true);
            add_4x4(block, &mut pic.planes.y, at.offset, at.stride);
        } else if dc != 0 {
            add_dc_4x4(dc, &mut pic.planes.y, at.offset, at.stride);
        }
    }
}

/// An inter macroblock's luma residual: 4x4 or 8x8 blocks with the inter scaling lists.
pub(crate) fn luma_residual<L: Layout>(
    s: &Slice<'_>,
    pic: &mut Current,
    mb: usize,
    (qp, t8, intra): (u8, bool, bool),
    c: &mut Coeffs,
) {
    let origin = pic.place_in::<L>(mb, pic.planes.width, 16);
    let m = usize::from(qp % 6);
    if t8 {
        let scale = s.scales.s8.get(usize::from(!intra)).and_then(|l| l.get(m));
        for b8 in 0..4 {
            let (bx, by) = (2 * (b8 % 2), 2 * (b8 / 2));
            let at = luma_at(origin, bx, by);
            if c.coded & (0xF << (4 * b8)) != 0
                && let (Some(block), Some(scale)) = (c.luma8.get_mut(b8), scale)
            {
                scale_8x8(block, scale, qp);
                add_8x8(block, &mut pic.planes.y, at.offset, at.stride);
            }
        }
        return;
    }
    let list = if intra { 0 } else { 3 };
    let scale = s.scales.s4.get(list).and_then(|l| l.get(m));
    for (blk, &(bx, by)) in BLOCK_XY.iter().enumerate() {
        let at = luma_at(origin, usize::from(bx), usize::from(by));
        if c.coded & (1 << blk) != 0
            && let (Some(block), Some(scale)) = (c.luma.get_mut(blk), scale)
        {
            scale_4x4(block, scale, qp, false);
            add_4x4(block, &mut pic.planes.y, at.offset, at.stride);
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
    let (mx, my) = ((mb % pic.mbs_x) * 4, (mb / pic.mbs_x) * 4);
    let edges = edges::<L>(s, pic, mb, (mx, my, 4), 0);
    let (offset, stride) = pic.place_in::<L>(mb, pic.planes.width / 2, 8);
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
        let plane = if comp == 0 {
            &mut pic.planes.cb
        } else {
            &mut pic.planes.cr
        };
        match rows {
            Some(left) if intra => intra::predict_chroma_dc(plane, at, edges, left),
            None if intra => intra::predict_square::<8>(plane, at, mode, edges),
            _ => {}
        }
        let offset = s.chroma_offsets.get(comp).copied().unwrap_or(0);
        let qpc = chroma_qp(i32::from(qp), i32::from(offset));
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
            chroma_dc(dc, scale.first().copied().unwrap_or(0), qpc);
        }
        let coded = c.chroma_coded.get(comp).copied().unwrap_or(0);
        for (blk, (block, &dc)) in blocks.iter_mut().zip(dc.iter()).enumerate() {
            let at = offset_of(at, blk);
            if coded & (1 << blk) != 0 {
                block[0] = dc;
                scale_4x4(block, scale, qpc, true);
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
pub(crate) fn pcm<L: Layout>(pic: &mut Current, mb: usize, samples: &[u8; 384]) {
    let (luma, chroma) = samples.split_at(256);
    let (cb, cr) = chroma.split_at(64);
    let w = pic.planes.width;
    let (first, stride) = pic.place_in::<L>(mb, w, 16);
    for (row, line) in luma.as_chunks::<16>().0.iter().enumerate() {
        let at = first + row * stride;
        if let Some(dst) = pic.planes.y.get_mut(at..at + 16) {
            dst.copy_from_slice(line);
        }
    }
    let (first, stride) = pic.place_in::<L>(mb, w / 2, 8);
    for (plane, data) in [(&mut pic.planes.cb, cb), (&mut pic.planes.cr, cr)] {
        for (row, line) in data.as_chunks::<8>().0.iter().enumerate() {
            let at = first + row * stride;
            if let Some(dst) = plane.get_mut(at..at + 8) {
                dst.copy_from_slice(line);
            }
        }
    }
}
