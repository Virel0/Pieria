//! Reconstruction: each block of a row of superblocks predicted (8.5) and its residual
//! added (8.6), from what reading the tiles left in the grid and on the tapes.

use pieria_headers::vp9::{FrameHeader, segment_qindex};

use crate::grid::{Column, Grid, Mi};
use crate::inter::{self, Bounds, Scale, Scratch, Shape};
use crate::intra::{self, Edges};
use crate::picture::{Picture, Sample, Shared};
use crate::simd;
use crate::tables::quant::{AC_QLOOKUP, DC_QLOOKUP};
use crate::tables::sizes as t;
use crate::tape::Tape;
use crate::tile::tokens::{plane_4x4, scan_of, tx_type_of, uv_tx_size};
use crate::tile::{BLOCK_8X8, BLOCK_64X64};
use crate::transform::{self, Inverse, InverseAdd};
use crate::util::{at, idx, pair, row};

/// What a frame is reconstructed under.
pub(crate) struct Recon<'a, T: Sample> {
    pub(crate) grid: &'a Grid,
    /// `Lossless`.
    pub(crate) lossless: bool,
    /// The frames `LAST_FRAME` to `ALTREF_FRAME` name, each with its scale; none where the
    /// frame may not be predicted from.
    pub(crate) refs: [Option<(&'a Shared<T>, Scale)>; 3],
    /// `get_dc_quant( plane )` and `get_ac_quant( plane )` by segment, for luma and chroma.
    pub(crate) quant: [[[i32; 2]; 2]; 8],
    pub(crate) buffers: &'a mut Buffers<T>,
}

/// A reconstruction's buffers.
pub(crate) struct Buffers<T> {
    scratch: Scratch<T>,
    /// `Dequant`, all zeros between transform blocks.
    block: Vec<i32>,
    /// The second prediction of a block predicted from two frames.
    second: Vec<T>,
}

impl<T: Sample> Default for Buffers<T> {
    fn default() -> Self {
        Self {
            scratch: Scratch::default(),
            block: vec![0; 1024],
            second: vec![T::default(); 4096],
        }
    }
}

/// `get_dc_quant` and `get_ac_quant` (8.6.1) for every segment of the frame `h`.
pub(crate) fn quantizers(h: &FrameHeader) -> [[[i32; 2]; 2]; 8] {
    let depth = usize::from(h.color.bit_depth.saturating_sub(8) >> 1);
    let q = &h.quantization;
    let step = |table: &[[u16; 256]; 3], b: i32| {
        i32::from(at(row(table, depth), b.clamp(0, 255) as usize))
    };
    std::array::from_fn(|segment| {
        let index = i32::from(segment_qindex(h, segment));
        let dc = |delta: i8| step(&DC_QLOOKUP, index + i32::from(delta));
        let ac = |delta: i8| step(&AC_QLOOKUP, index + i32::from(delta));
        [
            [dc(q.delta_q_y_dc), ac(0)],
            [dc(q.delta_q_uv_dc), ac(q.delta_q_uv_ac)],
        ]
    })
}

/// Where reconstruction is on a tape.
struct Cursor<'t> {
    eobs: &'t [u16],
    coefs: &'t [i32],
}

impl<'t> Cursor<'t> {
    /// Passes over the next `n` transform blocks.
    fn pass(&mut self, n: usize) {
        for _ in 0..n {
            self.next();
        }
    }

    /// The coefficients of the next transform block.
    fn next(&mut self) -> &'t [i32] {
        let Some((&eob, rest)) = self.eobs.split_first() else {
            return &[];
        };
        self.eobs = rest;
        let (now, later) = self
            .coefs
            .split_at_checked(usize::from(eob))
            .unwrap_or_default();
        self.coefs = later;
        now
    }
}

/// A transform block to reconstruct.
#[derive(Debug, Clone, Copy)]
struct Transform {
    plane: usize,
    x: usize,
    y: usize,
    tx: usize,
    tx_type: u8,
    segment: u8,
}

impl<T: Sample> Recon<'_, T> {
    /// Reconstructs row `sb_row` of superblocks of the tile column `column` into `cur`, its
    /// coefficients row `taped` of `tape`.
    pub(crate) fn row(
        &mut self,
        cur: &mut Picture<T>,
        column: &Column,
        (tape, taped): (&Tape, usize),
        sb_row: usize,
    ) {
        let [eobs, coefs] = at(&tape.rows, taped);
        let mut cursor = Cursor {
            eobs: tape.eobs.get(eobs..).unwrap_or_default(),
            coefs: tape.coefs.get(coefs..).unwrap_or_default(),
        };
        for c in (column.start..column.end).step_by(8) {
            self.partition(cur, column, &mut cursor, [sb_row * 8, c], BLOCK_64X64);
        }
    }

    /// Finds the blocks of the `bsize` block at (`r`, `c`) again, in the order they were read
    /// (6.4.3), and reconstructs each.
    fn partition(
        &mut self,
        cur: &mut Picture<T>,
        column: &Column,
        cursor: &mut Cursor<'_>,
        [r, c]: [usize; 2],
        bsize: usize,
    ) {
        let grid = self.grid;
        if r >= grid.rows || c >= grid.cols {
            return;
        }
        let Some(mi) = column.get(r, c).copied() else {
            return;
        };
        let size = usize::from(mi.size);
        let half = idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, bsize) >> 1;
        let is = |partition: usize| size == idx(row(&t::SUBSIZE_LOOKUP, partition), bsize);
        if bsize == BLOCK_8X8 || is(0) {
            self.block(cur, &mi, [r, c], column.start, cursor);
        } else if is(1) {
            self.block(cur, &mi, [r, c], column.start, cursor);
            if r + half < grid.rows
                && let Some(mi) = column.get(r + half, c).copied()
            {
                self.block(cur, &mi, [r + half, c], column.start, cursor);
            }
        } else if is(2) {
            self.block(cur, &mi, [r, c], column.start, cursor);
            if c + half < grid.cols
                && let Some(mi) = column.get(r, c + half).copied()
            {
                self.block(cur, &mi, [r, c + half], column.start, cursor);
            }
        } else {
            let sub = idx(row(&t::SUBSIZE_LOOKUP, 3), bsize);
            for (dr, dc) in [(0, 0), (0, half), (half, 0), (half, half)] {
                self.partition(cur, column, cursor, [r + dr, c + dc], sub);
            }
        }
    }

    /// Predicts and reconstructs the block `mi` at (`r`, `c`) (6.4.21).
    fn block(
        &mut self,
        cur: &mut Picture<T>,
        mi: &Mi,
        [r, c]: [usize; 2],
        tile_start: usize,
        cursor: &mut Cursor<'_>,
    ) {
        let size = usize::from(mi.size);
        let sub = cur.sub;
        let uv_tx = uv_tx_size(size, mi.tx_size, sub);
        let inter = mi.is_inter();
        for plane in 0..3 {
            let tx = usize::from(if plane > 0 { uv_tx } else { mi.tx_size });
            let step = 1 << tx;
            let [w4, h4] = plane_4x4(size, plane, sub);
            let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
            let (base_x, base_y) = ((c * 8) >> sx, (r * 8) >> sy);
            let (max_x, max_y) = ((self.grid.cols * 8) >> sx, (self.grid.rows * 8) >> sy);
            if plane >= cur.decoded {
                if !mi.skip {
                    // The transform blocks that start in the frame are on the tape.
                    let across = w4.min((max_x - base_x).div_ceil(4)).div_ceil(step);
                    let down = h4.min((max_y - base_y).div_ceil(4)).div_ceil(step);
                    cursor.pass(across * down);
                }
                continue;
            }
            if inter && size < BLOCK_8X8 {
                for y in 0..h4 {
                    for x in 0..w4 {
                        let at = [base_x + 4 * x, base_y + 4 * y];
                        self.predict_inter(cur, mi, [r, c], plane, at, [4, 4], y * w4 + x);
                    }
                }
            } else if inter {
                self.predict_inter(
                    cur,
                    mi,
                    [r, c],
                    plane,
                    [base_x, base_y],
                    [w4 * 4, h4 * 4],
                    0,
                );
            }
            let mut block_idx = 0;
            for y in (0..h4).step_by(step) {
                for x in (0..w4).step_by(step) {
                    let (x0, y0) = (base_x + 4 * x, base_y + 4 * y);
                    let mode = if size < BLOCK_8X8 {
                        at(&mi.sub_modes, block_idx)
                    } else {
                        mi.y_mode
                    };
                    block_idx += 1;
                    if x0 >= max_x || y0 >= max_y {
                        continue;
                    }
                    if !inter {
                        let edges = Edges {
                            have_left: c > tile_start || x > 0,
                            have_above: r > 0 || y > 0,
                            not_on_right: x + step < w4,
                            max_x: max_x - 1,
                            max_y: max_y - 1,
                            bit_depth: cur.bit_depth,
                        };
                        let mode = if plane > 0 { mi.uv_mode } else { mode };
                        if let Some(samples) = cur.planes.get_mut(plane) {
                            intra::predict(samples, [x0, y0], 4 << tx, mode, &edges);
                        }
                    }
                    if mi.skip {
                        continue;
                    }
                    let coefs = cursor.next();
                    if !coefs.is_empty() {
                        let mode = if inter { 10 } else { mode };
                        let transform = Transform {
                            plane,
                            x: x0,
                            y: y0,
                            tx,
                            tx_type: tx_type_of(plane, tx, self.lossless, mode),
                            segment: mi.segment_id,
                        };
                        self.reconstruct(cur, transform, coefs);
                    }
                }
            }
        }
    }

    /// The reconstruct process (8.6.2) for the transform block `b` with the coefficients
    /// `coefs`, in scan order.
    fn reconstruct(&mut self, cur: &mut Picture<T>, b: Transform, coefs: &[i32]) {
        let n = 4usize << b.tx;
        let Some(block) = self.buffers.block.get_mut(..n * n) else {
            return;
        };
        // The block is all zeros between transform blocks.
        let [dc, ac] = row(
            row(&self.quant, usize::from(b.segment)),
            usize::from(b.plane > 0),
        );
        let scan = scan_of(b.tx, b.tx_type);
        let mut last = 0;
        for (i, (&pos, &coef)) in scan.iter().zip(coefs).enumerate() {
            let q = if i == 0 { *dc } else { *ac };
            let value = coef.wrapping_mul(q);
            if let Some(slot) = block.get_mut(usize::from(pos)) {
                *slot = if b.tx == 3 { value / 2 } else { value };
            }
            last = last.max(usize::from(pos));
        }
        let job = Inverse {
            block,
            n: b.tx + 2,
            tx_type: b.tx_type,
            lossless: self.lossless,
            rows: (last >> (b.tx + 2)) + 1,
        };
        let max = (1 << cur.bit_depth) - 1;
        let Some(samples) = cur.planes.get_mut(b.plane) else {
            return;
        };
        if cur.bit_depth == 8 {
            let stride = samples.stride;
            let dst = samples.rest_mut(b.x, b.y);
            simd::both(InverseAdd {
                job,
                dst,
                stride,
                max,
            });
            // The transform left the coefficients where they were.
            for &pos in scan.iter().take(coefs.len()) {
                if let Some(slot) = self.buffers.block.get_mut(usize::from(pos)) {
                    *slot = 0;
                }
            }
            return;
        }
        transform::inverse(job, cur.bit_depth);
        let Some(block) = self.buffers.block.get_mut(..n * n) else {
            return;
        };
        for (out, residual) in samples.rows_mut(b.x, b.y).zip(block.chunks_exact(n)) {
            for (out, &residual) in out.iter_mut().zip(residual) {
                *out = T::of(out.get().wrapping_add(residual).clamp(0, max));
            }
        }
        block.fill(0);
    }

    /// The motion vector selection process (8.5.2.1).
    fn select_mv(
        mi: &Mi,
        plane: usize,
        list: usize,
        block_idx: usize,
        sub: [usize; 2],
    ) -> [i16; 2] {
        let mv = |b: usize| mi.mv.get(b).map_or([0; 2], |m| pair(m, list));
        if plane == 0 || usize::from(mi.size) >= BLOCK_8X8 || sub == [0, 0] {
            return mv(block_idx);
        }
        let blocks: &[usize] = match sub {
            [0, _] => &[block_idx, block_idx + 2],
            [_, 0] => &[block_idx, block_idx + 1],
            _ => &[0, 1, 2, 3],
        };
        let half = blocks.len() as i32 / 2;
        [0, 1].map(|comp| {
            let sum: i32 = blocks.iter().map(|&b| i32::from(pair(&mv(b), comp))).sum();
            let rounded = if sum < 0 { sum - half } else { sum + half };
            (rounded / (2 * half)) as i16
        })
    }

    /// The inter prediction process (8.5.2) for the `w` by `h` samples at `at` of `plane`.
    #[allow(
        clippy::too_many_arguments,
        reason = "the inputs the specification lists"
    )]
    fn predict_inter(
        &mut self,
        cur: &mut Picture<T>,
        mi: &Mi,
        [r, c]: [usize; 2],
        plane: usize,
        at: [usize; 2],
        [w, h]: [usize; 2],
        block_idx: usize,
    ) {
        let sub_of = cur.sub;
        let sub = if plane > 0 { cur.sub } else { [0, 0] };
        let size = usize::from(mi.size);
        let bounds = Bounds {
            mi: [c, r],
            size8: [
                idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, size),
                idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, size),
            ],
            frame: [self.grid.cols, self.grid.rows],
        };
        let compound = mi.ref_frame[1] > 0;
        let depth = cur.bit_depth;
        let Some(out) = cur.planes.get_mut(plane) else {
            return;
        };
        let stride = out.stride;
        let out = out.rest_mut(at[0], at[1]);
        for list in 0..1 + usize::from(compound) {
            // The second prediction goes beside the first, to be averaged with it.
            let (dst, dst_stride) = if list == 0 {
                (&mut *out, stride)
            } else {
                (self.buffers.second.get_mut(..w * h).unwrap_or_default(), w)
            };
            let reference = (pair(&mi.ref_frame, list) - 1).max(0) as usize;
            let found = self.refs.get(reference).copied().flatten();
            let found = found
                .and_then(|(picture, scale)| Some((picture, scale, picture.planes.get(plane)?)));
            let Some((picture, scale, samples)) = found else {
                for line in dst.chunks_mut(dst_stride.max(1)).take(h) {
                    line.iter_mut()
                        .take(w)
                        .for_each(|s| *s = T::of(1 << (depth - 1)));
                }
                continue;
            };
            let mv = Self::select_mv(mi, plane, list, block_idx, sub_of);
            let start = inter::scale_mv(scale, at, sub, inter::clamp_mv(mv, &bounds, sub));
            let shape = Shape {
                size: [w, h],
                filter: mi.interp_filter,
                bit_depth: depth,
            };
            let last = inter::last_of(picture, plane);
            // The last row of the reference the block reads, which another thread may
            // still be decoding.
            let whole = start.step_y == 16 && start.y & 15 == 0;
            let taps = if whole { 0 } else { 5 };
            let bottom = ((start.y + start.step_y * (h as i64 - 1)) >> 4) + taps;
            let bottom = (bottom.max(0) as usize).min(last[1]);
            picture.wait(bottom, samples.rows);
            inter::block(
                samples,
                last,
                start,
                shape,
                &mut self.buffers.scratch,
                (dst, dst_stride),
            );
        }
        if compound {
            let lines = out
                .chunks_mut(stride.max(1))
                .zip(self.buffers.second.chunks_exact(w))
                .take(h);
            for (line, second) in lines {
                for (a, &b) in line.iter_mut().zip(second) {
                    *a = T::of((a.get() + b.get() + 1) >> 1);
                }
            }
        }
    }
}
