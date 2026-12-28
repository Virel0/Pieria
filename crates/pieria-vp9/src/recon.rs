//! Reconstruction: each block of a row of superblocks predicted (8.5) and its residual
//! added (8.6), from what reading the tiles left in the grid and on the tapes.

use pieria_headers::vp9::{FrameHeader, segment_qindex};

use crate::grid::{Column, Grid, Mi, Mv, SubMvs};
use crate::inter::{self, Bounds, Scale, Scratch, Shape};
use crate::intra::{self, Edges};
use crate::picture::{Picture, Sample, Shared};
use crate::simd;
use crate::tables::quant::{AC_QLOOKUP, DC_QLOOKUP};
use crate::tables::sizes as t;
use crate::tape::{Coef, Tape};
use crate::tile::tokens::{plane_4x4, tx_type_of, uv_tx_size};
use crate::tile::{BLOCK_8X8, BLOCK_64X64};
use crate::transform::reach::SIXTEEN;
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
    counts: &'t [u16],
    coefs: &'t [Coef],
}

impl<'t> Cursor<'t> {
    /// Passes over the next `n` transform blocks.
    fn pass(&mut self, n: usize) {
        for _ in 0..n {
            self.next();
        }
    }

    /// The coefficients of the next transform block that aren't 0.
    fn next(&mut self) -> &'t [Coef] {
        let Some((&count, rest)) = self.counts.split_first() else {
            return &[];
        };
        self.counts = rest;
        let (now, later) = self
            .coefs
            .split_at_checked(usize::from(count))
            .unwrap_or_default();
        self.coefs = later;
        now
    }
}

/// The part of a block a plane has.
#[derive(Debug, Clone, Copy)]
struct Part {
    plane: usize,
    /// The size of its transform blocks.
    tx: usize,
    /// Its width and height, and how much of each is in the frame, in blocks of 4 by 4 samples.
    size: [usize; 2],
    held: [usize; 2],
    /// Its first sample, and where the frame's blocks end.
    base: [usize; 2],
    end: [usize; 2],
    /// Whether it has samples of its tile to its left, and of the frame above it.
    have: [bool; 2],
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
        let [counts, coefs] = at(&tape.rows, taped);
        let mut cursor = Cursor {
            counts: tape.counts.get(counts..).unwrap_or_default(),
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
            self.block(cur, &mi, [r, c], column, cursor);
        } else if is(1) {
            self.block(cur, &mi, [r, c], column, cursor);
            if r + half < grid.rows
                && let Some(mi) = column.get(r + half, c).copied()
            {
                self.block(cur, &mi, [r + half, c], column, cursor);
            }
        } else if is(2) {
            self.block(cur, &mi, [r, c], column, cursor);
            if c + half < grid.cols
                && let Some(mi) = column.get(r, c + half).copied()
            {
                self.block(cur, &mi, [r, c + half], column, cursor);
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
        column: &Column,
        cursor: &mut Cursor<'_>,
    ) {
        let size = usize::from(mi.size);
        let sub = cur.sub;
        let uv_tx = uv_tx_size(size, mi.tx_size, sub);
        let bounds = Bounds {
            mi: [c, r],
            size8: [
                idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, size),
                idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, size),
            ],
            frame: [self.grid.cols, self.grid.rows],
        };
        for plane in 0..3 {
            let [w4, h4] = plane_4x4(size, plane, sub);
            let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
            let base = [(c * 8) >> sx, (r * 8) >> sy];
            let end = [(self.grid.cols * 8) >> sx, (self.grid.rows * 8) >> sy];
            let part = Part {
                plane,
                tx: usize::from(if plane > 0 { uv_tx } else { mi.tx_size }),
                size: [w4, h4],
                held: [
                    w4.min((end[0] - base[0]).div_ceil(4)),
                    h4.min((end[1] - base[1]).div_ceil(4)),
                ],
                base,
                end,
                have: [c > column.start, r > 0],
            };
            if plane >= cur.decoded {
                if !mi.skip {
                    // The transform blocks that start in the frame are on the tape.
                    let [across, down] = part.held.map(|n| n.div_ceil(1 << part.tx));
                    cursor.pass(across * down);
                }
                continue;
            }
            if !mi.is_inter() {
                self.intra(cur, mi, part, cursor);
                continue;
            }
            if size < BLOCK_8X8 {
                let mvs = column.sub_mvs(r, c, mi);
                for y in 0..h4 {
                    for x in 0..w4 {
                        let at = [base[0] + 4 * x, base[1] + 4 * y];
                        let sub = if plane > 0 { sub } else { [0, 0] };
                        let mv = Self::select_mv(&mvs, y * w4 + x, sub);
                        self.predict_inter(cur, (mi, mv), &bounds, plane, at, [4, 4]);
                    }
                }
            } else {
                self.predict_inter(cur, (mi, mi.mv), &bounds, plane, base, [w4 * 4, h4 * 4]);
            }
            if !mi.skip {
                self.residual(cur, mi, part, cursor);
            }
        }
    }

    /// Reconstructs the transform blocks of `part` of the inter block `mi`, which is predicted.
    fn residual(&mut self, cur: &mut Picture<T>, mi: &Mi, part: Part, cursor: &mut Cursor<'_>) {
        let step = 1 << part.tx;
        let tx_type = tx_type_of(part.plane, part.tx, self.lossless, 10);
        for y in (0..part.held[1]).step_by(step) {
            for x in (0..part.held[0]).step_by(step) {
                let coefs = cursor.next();
                if coefs.is_empty() {
                    continue;
                }
                let transform = Transform {
                    plane: part.plane,
                    x: part.base[0] + 4 * x,
                    y: part.base[1] + 4 * y,
                    tx: part.tx,
                    tx_type,
                    segment: mi.segment_id,
                };
                self.reconstruct(cur, transform, coefs);
            }
        }
    }

    /// Predicts and reconstructs the transform blocks of `part` of the intra block `mi`, one
    /// after the other, as each is predicted from those before it.
    fn intra(&mut self, cur: &mut Picture<T>, mi: &Mi, part: Part, cursor: &mut Cursor<'_>) {
        let step = 1 << part.tx;
        for y in (0..part.held[1]).step_by(step) {
            for x in (0..part.held[0]).step_by(step) {
                let [x0, y0] = [part.base[0] + 4 * x, part.base[1] + 4 * y];
                let mode = if usize::from(mi.size) < BLOCK_8X8 {
                    // Four blocks of 4 by 4 samples.
                    at(&mi.sub_modes, y * part.size[0] + x)
                } else {
                    mi.y_mode
                };
                let edges = Edges {
                    have_left: part.have[0] || x > 0,
                    have_above: part.have[1] || y > 0,
                    not_on_right: x + step < part.size[0],
                    max_x: part.end[0] - 1,
                    max_y: part.end[1] - 1,
                    bit_depth: cur.bit_depth,
                };
                let predicted = if part.plane > 0 { mi.uv_mode } else { mode };
                if let Some(samples) = cur.planes.get_mut(part.plane) {
                    intra::predict(samples, [x0, y0], 4 << part.tx, predicted, &edges);
                }
                if mi.skip {
                    continue;
                }
                let coefs = cursor.next();
                if !coefs.is_empty() {
                    let transform = Transform {
                        plane: part.plane,
                        x: x0,
                        y: y0,
                        tx: part.tx,
                        tx_type: tx_type_of(part.plane, part.tx, self.lossless, mode),
                        segment: mi.segment_id,
                    };
                    self.reconstruct(cur, transform, coefs);
                }
            }
        }
    }

    /// The reconstruct process (8.6.2) for the transform block `b` with the coefficients
    /// `coefs`, those that aren't 0.
    fn reconstruct(&mut self, cur: &mut Picture<T>, b: Transform, coefs: &[Coef]) {
        let n = 4usize << b.tx;
        let Some(block) = self.buffers.block.get_mut(..n * n) else {
            return;
        };
        // The block is all zeros between transform blocks.
        let [dc, ac] = row(
            row(&self.quant, usize::from(b.segment)),
            usize::from(b.plane > 0),
        );
        let halved = u32::from(b.tx == 3);
        // The farthest of them, and their sum with the signs dropped.
        let (mut last, mut sum) = (0, 0u32);
        for &coef in coefs {
            let pos = coef.pos();
            let q = if pos == 0 { *dc } else { *ac };
            let value = coef.value().wrapping_mul(q);
            // Towards 0, as `/ 2` goes.
            let value = (value + ((value >> 31) & halved as i32)) >> halved;
            if let Some(slot) = block.get_mut(pos) {
                *slot = value;
            }
            last = last.max(pos);
            sum = sum.saturating_add(value.unsigned_abs());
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
        if cur.bit_depth == 8 || sum < SIXTEEN {
            let stride = samples.stride;
            let dst = samples.rest_mut(b.x, b.y);
            simd::both(InverseAdd {
                job,
                dst,
                stride,
                max,
            });
            // The transform left the coefficients where they were.
            for &coef in coefs {
                if let Some(slot) = self.buffers.block.get_mut(coef.pos()) {
                    *slot = 0;
                }
            }
            return;
        }
        transform::inverse(job, sum);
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

    /// The motion vector selection process (8.5.2.1) for 4x4 block `block_idx` of a plane
    /// subsampled by `sub` of a block smaller than 8 by 8, by reference list.
    fn select_mv(mvs: &SubMvs, block_idx: usize, sub: [usize; 2]) -> [Mv; 2] {
        if sub == [0, 0] {
            return at(mvs, block_idx);
        }
        let blocks: &[usize] = match sub {
            [0, _] => &[block_idx, block_idx + 2],
            [_, 0] => &[block_idx, block_idx + 1],
            _ => &[0, 1, 2, 3],
        };
        let half = blocks.len() as i32 / 2;
        [0, 1].map(|list| {
            [0, 1].map(|comp| {
                let one = |&b: &usize| i32::from(pair(&pair(&at(mvs, b), list), comp));
                let sum: i32 = blocks.iter().map(one).sum();
                let rounded = if sum < 0 { sum - half } else { sum + half };
                (rounded / (2 * half)) as i16
            })
        })
    }

    /// The inter prediction process (8.5.2) for the `w` by `h` samples at `at` of `plane`, moved by
    /// `mvs`, by reference list.
    fn predict_inter(
        &mut self,
        cur: &mut Picture<T>,
        (mi, mvs): (&Mi, [Mv; 2]),
        bounds: &Bounds,
        plane: usize,
        at: [usize; 2],
        [w, h]: [usize; 2],
    ) {
        let sub = if plane > 0 { cur.sub } else { [0, 0] };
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
            let mv = pair(&mvs, list);
            let start = inter::scale_mv(scale, at, sub, inter::clamp_mv(mv, bounds, sub));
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
