//! Choosing how to code each superblock, and reconstructing it as the decoder will.
//!
//! The partition is searched from 32 × 32 down to 8 × 8, squares only: each square that fits
//! in the frame is coded whole and as four quarters, and the cheaper kept, by distortion plus
//! `lambda` times an estimate of the bits. 64 × 64 squares are always split. A block's luma
//! mode is picked among the four that predict it best by the sum of absolute differences, with
//! each of the transform types its size allows; its chroma mode likewise, with the transform
//! type the mode implies (`Mode_To_Txfm`). Levels are rounded with a dead zone, and levels of
//! ±1 that cost more than they save are dropped. Every trial is reconstructed exactly as 7.11.2
//! and 7.12.3 do, since later blocks predict from the result. Inter frames add the inter
//! blocks of `inter`, and squares of 64 × 64 coded whole as inter blocks without residual.

mod fast;
mod inter;

use crate::forward::Forward;
use crate::frame::{Block, Decoded, Entry, Node, SB4, TileState};
use crate::inter::Reference;
use crate::plane::Plane;
use crate::predict::{Edges, Place, edges, predict};
use crate::preset::Effort;
use crate::quant::{Quantizer, end_of_block, estimate_bits, trim};
use crate::simd;
use crate::tables::{MODE_TO_TXFM, in_intra_set, mode, tx_type};
use crate::transform::inverse_2d;

/// Lagrange multiplier per squared sample step: with the quantizer's step in samples `Δ`
/// (an AC step over 8, for every square transform size), a bit is worth `LAMBDA · Δ²` of
/// squared error.
const LAMBDA: f64 = 0.13;

/// The Lagrange multiplier of a frame at `quantizer`: what a bit is worth in squared error.
pub(crate) fn lambda(quantizer: &Quantizer) -> f64 {
    let step = f64::from(quantizer.ac()) / 8.0;
    LAMBDA * step * step
}

/// The result of coding one transform block one way.
struct Trial {
    levels: Vec<i32>,
    recon: Vec<i32>,
    cost: f64,
}

/// What a square's coding changes, to put back when another way wins.
struct Snapshot {
    r: usize,
    c: usize,
    n: usize,
    planes: [Vec<u16>; 3],
    grid: Vec<Entry>,
    decoded: Decoded,
}

/// Searches and reconstructs the superblocks of a tile.
pub(crate) struct Search<'a> {
    frame: TileState<'a>,
    forward: &'a Forward,
    quantizer: Quantizer,
    lambda: f64,
    /// Whether blocks may have coefficients; without, every block is its prediction.
    coefficients: bool,
    /// The frame inter blocks predict from, in an inter frame.
    reference: Option<&'a Reference<'a>>,
    /// What the search tries.
    effort: Effort,
}

impl<'a> Search<'a> {
    /// A search over the tile of `frame` with the transforms of `forward`, sending
    /// coefficients if `coefficients`, and predicting from `reference` too in an inter frame.
    pub(crate) fn new(
        frame: TileState<'a>,
        forward: &'a Forward,
        coefficients: bool,
        reference: Option<&'a Reference<'a>>,
    ) -> Self {
        let quantizer = Quantizer::new(frame.bit_depth, frame.qindex);
        Self {
            frame,
            forward,
            quantizer,
            lambda: lambda(&quantizer),
            coefficients,
            reference,
            effort: crate::preset::Preset::SLOWEST.effort(),
        }
    }

    /// The search trying what `effort` says.
    pub(crate) fn with_effort(mut self, effort: Effort) -> Self {
        self.effort = effort;
        self
    }

    /// The tile's state: its reconstruction and grid so far.
    pub(crate) fn finish(self) -> TileState<'a> {
        self.frame
    }

    /// The tile's state, to copy in what the search reads of other superblock rows.
    pub(crate) fn state_mut(&mut self) -> &mut TileState<'a> {
        &mut self.frame
    }

    /// Decides and reconstructs the superblock at 4 × 4 block row `r`, column `c`.
    pub(crate) fn superblock(&mut self, r: usize, c: usize) -> Node {
        let tile = self.frame.tile;
        self.frame.decoded.clear(r, c, tile);
        match self.reference {
            Some(reference) if self.effort.fast => self.fast_node(r, c, 4, reference, [0, 0]),
            Some(_) => self.partition(r, c, 4).0,
            None => self.split(r, c, 4).0,
        }
    }

    fn split(&mut self, r: usize, c: usize, bsl: u32) -> (Node, f64) {
        let half = 1usize << (bsl - 1);
        let (a, ca) = self.partition(r, c, bsl - 1);
        let (b, cb) = self.partition(r, c + half, bsl - 1);
        let (d, cd) = self.partition(r + half, c, bsl - 1);
        let (e, ce) = self.partition(r + half, c + half, bsl - 1);
        (
            Node::Split(Box::new([a, b, d, e])),
            ca + cb + cd + ce + self.lambda,
        )
    }

    fn partition(&mut self, r: usize, c: usize, bsl: u32) -> (Node, f64) {
        if r >= self.frame.mi_rows || c >= self.frame.mi_cols {
            return (Node::Outside, 0.0);
        }
        let half = 1usize << (bsl - 1);
        let whole = r + half < self.frame.mi_rows && c + half < self.frame.mi_cols;
        if bsl == 1 {
            return self.leaf(r, c, bsl);
        }
        if !whole {
            return self.split(r, c, bsl);
        }
        let before = self.save(r, c, bsl);
        let (none, none_cost) = self.leaf(r, c, bsl);
        // A 64 × 64 square coded whole is always without residual: only smaller ones stop.
        if !self.effort.split_skipped && bsl < 4 && matches!(&none, Node::Block(b) if b.skip) {
            return (none, none_cost);
        }
        let after = self.save(r, c, bsl);
        self.restore(&before);
        let (split, split_cost) = self.split(r, c, bsl);
        if none_cost <= split_cost {
            self.restore(&after);
            (none, none_cost)
        } else {
            (split, split_cost)
        }
    }

    /// Codes the square at `r`, `c` as one block: intra, or in an inter frame the cheaper of
    /// inter and intra.
    fn leaf(&mut self, r: usize, c: usize, bsl: u32) -> (Node, f64) {
        match self.reference {
            Some(reference) => self.inter_frame_leaf(r, c, bsl, reference),
            None => self.intra_leaf(r, c, bsl),
        }
    }

    /// Codes the square at `r`, `c` as an intra block.
    fn intra_leaf(&mut self, r: usize, c: usize, bsl: u32) -> (Node, f64) {
        let (y_mode, tx_type, luma, luma_cost) = self.luma(r, c, bsl);
        let (uv_mode, u, v, chroma_cost) = self.chroma(r, c, bsl);
        let skip = [&luma, &u, &v].iter().all(|l| l.iter().all(|&x| x == 0));
        let block = Block {
            r,
            c,
            bsl,
            y_mode,
            uv_mode,
            tx_type,
            skip,
            levels: [luma, u, v],
            inter: None,
        };
        self.frame.grid.store(&block);
        (
            Node::Block(Box::new(block)),
            luma_cost + chroma_cost + self.lambda,
        )
    }

    fn luma(&mut self, r: usize, c: usize, bsl: u32) -> (u8, u8, Vec<i32>, f64) {
        let tx = bsl as usize;
        let log2 = bsl + 2;
        let (x, y) = (c * 4, r * 4);
        let place = self.place(0, x, y, log2, r, c);
        let e = edges(&self.frame.recon[0], &place);
        let source = block(&self.frame.source[0], x, y, 1 << log2);
        let kinds: &[u8] = if tx == 3 {
            &[tx_type::DCT_DCT]
        } else {
            &[
                tx_type::DCT_DCT,
                tx_type::ADST_DCT,
                tx_type::DCT_ADST,
                tx_type::ADST_ADST,
            ]
        };
        let mut best: Option<(u8, u8, Trial)> = None;
        // Every mode with every type, or each mode with the DCT and the best with the rest.
        let (first, rest) = if self.effort.all_kinds {
            (kinds, &[][..])
        } else {
            kinds.split_at(1)
        };
        for m in self.candidates(&[(&e, &source)], &place) {
            let mut pred = vec![0; source.len()];
            predict(&e, &place, m, 0, &mut pred);
            for &kind in first {
                let mut trial = self.trial(0, x, y, tx, kind, &pred, &source);
                trial.cost += self.lambda * mode_bits(m);
                if best.as_ref().is_none_or(|(_, _, b)| trial.cost < b.cost) {
                    best = Some((m, kind, trial));
                }
            }
        }
        if let (Some((m, _, _)), false) = (best.as_ref(), rest.is_empty()) {
            let m = *m;
            let mut pred = vec![0; source.len()];
            predict(&e, &place, m, 0, &mut pred);
            for &kind in rest {
                let mut trial = self.trial(0, x, y, tx, kind, &pred, &source);
                trial.cost += self.lambda * mode_bits(m);
                if best.as_ref().is_none_or(|(_, _, b)| trial.cost < b.cost) {
                    best = Some((m, kind, trial));
                }
            }
        }
        let (m, kind, trial) = best.unwrap_or((mode::DC, tx_type::DCT_DCT, empty()));
        self.apply(0, x, y, 1 << log2, &trial.recon);
        self.mark(0, r, c, 1 << (log2 - 2));
        (m, kind, trial.levels, trial.cost)
    }

    fn chroma(&mut self, r: usize, c: usize, bsl: u32) -> (u8, Vec<i32>, Vec<i32>, f64) {
        let tx = bsl as usize - 1;
        let log2 = bsl + 1;
        let (x, y) = (c * 2, r * 2);
        let place = self.place(1, x, y, log2, r, c);
        let eu = edges(&self.frame.recon[1], &place);
        let ev = edges(&self.frame.recon[2], &place);
        let su = block(&self.frame.source[1], x, y, 1 << log2);
        let sv = block(&self.frame.source[2], x, y, 1 << log2);
        let set = if tx >= 2 { 2 } else { 1 };
        let mut best: Option<(u8, Trial, Trial)> = None;
        for m in self.candidates(&[(&eu, &su), (&ev, &sv)], &place) {
            let kind = MODE_TO_TXFM.get(usize::from(m)).copied().unwrap_or(0);
            let kind = if in_intra_set(set, kind) {
                kind
            } else {
                tx_type::DCT_DCT
            };
            let mut pred = vec![0; su.len()];
            predict(&eu, &place, m, 0, &mut pred);
            let tu = self.trial(1, x, y, tx, kind, &pred, &su);
            predict(&ev, &place, m, 0, &mut pred);
            let tv = self.trial(2, x, y, tx, kind, &pred, &sv);
            let cost = tu.cost + tv.cost + self.lambda * mode_bits(m);
            if best
                .as_ref()
                .is_none_or(|(_, bu, bv)| cost < bu.cost + bv.cost)
            {
                let tu = Trial {
                    cost: cost - tv.cost,
                    ..tu
                };
                best = Some((m, tu, tv));
            }
        }
        let (m, tu, tv) = best.unwrap_or((mode::DC, empty(), empty()));
        for (plane, t) in [(1, &tu), (2, &tv)] {
            self.apply(plane, x, y, 1 << log2, &t.recon);
            self.mark(plane, r, c, 1 << (log2 - 2));
        }
        let cost = tu.cost + tv.cost;
        (m, tu.levels, tv.levels, cost)
    }

    /// The modes that predict the blocks `blocks` (edges and source) best, by the sum of
    /// absolute differences and a guess at their cost in bits.
    fn candidates(&self, blocks: &[(&Edges, &Vec<i32>)], place: &Place) -> Vec<u8> {
        let mut scored: Vec<(f64, u8)> = Vec::with_capacity(usize::from(mode::COUNT));
        let mut pred = vec![0; blocks.first().map_or(0, |b| b.1.len())];
        for m in 0..mode::COUNT {
            let mut sad = 0.0;
            for (e, source) in blocks {
                predict(e, place, m, 0, &mut pred);
                // A sum of integers well under 2^53: the same in any order.
                sad += simd::sad(source, &pred) as f64;
            }
            scored.push((sad + self.lambda.sqrt() * mode_bits(m), m));
        }
        scored.sort_by(|a, b| a.0.total_cmp(&b.0));
        scored
            .into_iter()
            .take(self.effort.intra_modes)
            .map(|(_, m)| m)
            .collect()
    }

    /// Codes the transform block at `x`, `y` of `plane` from `pred` one way.
    #[allow(clippy::too_many_arguments, reason = "one trial's inputs, all needed")]
    fn trial(
        &self,
        plane: usize,
        x: usize,
        y: usize,
        tx: usize,
        kind: u8,
        pred: &[i32],
        source: &[i32],
    ) -> Trial {
        let n = pred.len();
        let residual: Vec<i32> = source.iter().zip(pred).map(|(s, p)| s - p).collect();
        let mut coefficients = vec![0.0; n];
        self.forward
            .transform(&residual, tx, kind, &mut coefficients);
        let mut levels = vec![0; n];
        self.quantizer.quantize(&coefficients, tx, &mut levels);
        let step = f64::from(self.quantizer.ac()) / if tx >= 3 { 2.0 } else { 1.0 };
        trim(&coefficients, &mut levels, tx, step, self.lambda);
        if !self.coefficients {
            levels.fill(0);
        }
        let mut recon = pred.to_vec();
        if end_of_block(&levels, tx) > 0 {
            let mut dequant = vec![0; n];
            self.quantizer.dequantize(&levels, tx, &mut dequant);
            let mut res = vec![0; n];
            if inverse_2d(&dequant, tx, kind, self.frame.bit_depth, &mut res) {
                let max = (1i32 << self.frame.bit_depth) - 1;
                for (r, d) in recon.iter_mut().zip(&res) {
                    *r = (*r + d).clamp(0, max);
                }
            } else {
                // Coefficients whose inverse transform leaves the ranges 7.13.2 requires
                // aren't sent: the block is coded without them, as its prediction.
                levels.fill(0);
            }
        }
        let distortion = self.distortion(plane, x, y, &recon, source);
        let cost = distortion + self.lambda * estimate_bits(&levels, tx);
        Trial {
            levels,
            recon,
            cost,
        }
    }

    /// The squared error of `recon` against `source`, square blocks of `plane` at `x`, `y`,
    /// over the samples inside the visible frame.
    fn distortion(&self, plane: usize, x: usize, y: usize, recon: &[i32], source: &[i32]) -> f64 {
        let w = recon.len().isqrt();
        let (vw, vh) = self.frame.visible(plane);
        let mut distortion = 0.0;
        for (i, (rs, ss)) in recon.chunks(w).zip(source.chunks(w)).enumerate() {
            if y + i >= vh {
                break;
            }
            let visible = vw.saturating_sub(x).min(w);
            let (rs, ss) = (
                rs.get(..visible).unwrap_or(rs),
                ss.get(..visible).unwrap_or(ss),
            );
            // A sum of integers well under 2^53: the same in any order.
            distortion += simd::sse(rs, ss) as f64;
        }
        distortion
    }

    /// 7.11.2's inputs for the transform block at `x`, `y` of `plane`, of the block at `r`,
    /// `c`, `1 << log2` samples square.
    fn place(&self, plane: usize, x: usize, y: usize, log2: u32, r: usize, c: usize) -> Place {
        let sub = usize::from(plane > 0);
        let step = (1isize << log2) >> 2;
        let (sr, sc) = (((r % SB4) >> sub) as isize, ((c % SB4) >> sub) as isize);
        Place {
            x,
            y,
            log2,
            // AvailL and AvailU: is_inside( r, c - 1 ) and is_inside( r - 1, c ).
            left: c > self.frame.tile.col_start,
            above: r > self.frame.tile.row_start,
            above_right: self.frame.decoded.get(plane, sr - 1, sc + step),
            below_left: self.frame.decoded.get(plane, sr + step, sc - 1),
            max_x: ((self.frame.mi_cols * 4) >> sub) - 1,
            max_y: ((self.frame.mi_rows * 4) >> sub) - 1,
            bit_depth: self.frame.bit_depth,
        }
    }

    /// Writes `recon`, `w` samples square, into `plane` at `x`, `y`.
    fn apply(&mut self, plane: usize, x: usize, y: usize, w: usize, recon: &[i32]) {
        if let Some(p) = self.frame.recon.get_mut(plane) {
            for (i, line) in recon.chunks(w).enumerate() {
                for (dst, &v) in p.row_mut(x, y + i, w).iter_mut().zip(line) {
                    *dst = v as u16;
                }
            }
        }
    }

    /// Sets `BlockDecoded` for a transform block of `n` × `n` 4 × 4 blocks, of the block at
    /// `r`, `c`.
    fn mark(&mut self, plane: usize, r: usize, c: usize, n: usize) {
        let sub = usize::from(plane > 0);
        let (sr, sc) = ((r % SB4) >> sub, (c % SB4) >> sub);
        for i in 0..n {
            for j in 0..n {
                self.frame
                    .decoded
                    .set(plane, (sr + i) as isize, (sc + j) as isize, true);
            }
        }
    }

    fn save(&self, r: usize, c: usize, bsl: u32) -> Snapshot {
        let n = 1usize << bsl;
        let planes = std::array::from_fn(|plane| {
            let (x, y, w) = region(plane, r, c, n);
            let mut out = Vec::with_capacity(w * w);
            if let Some(p) = self.frame.recon.get(plane) {
                for i in 0..w {
                    out.extend_from_slice(p.row(x, y + i, w));
                }
            }
            out
        });
        Snapshot {
            r,
            c,
            n,
            planes,
            grid: self.frame.grid.save(r, c, n),
            decoded: self.frame.decoded,
        }
    }

    fn restore(&mut self, s: &Snapshot) {
        for (plane, saved) in s.planes.iter().enumerate() {
            let (x, y, w) = region(plane, s.r, s.c, s.n);
            if let Some(p) = self.frame.recon.get_mut(plane) {
                let mut rest = saved.as_slice();
                for i in 0..w {
                    let dst = p.row_mut(x, y + i, w);
                    let (line, tail) = rest.split_at(dst.len().min(rest.len()));
                    dst.copy_from_slice(line);
                    rest = tail;
                }
            }
        }
        self.frame.grid.restore(s.r, s.c, s.n, &s.grid);
        self.frame.decoded = s.decoded;
    }
}

/// Where the square of `n` 4 × 4 blocks at `r`, `c` lies in `plane`, and its side.
fn region(plane: usize, r: usize, c: usize, n: usize) -> (usize, usize, usize) {
    if plane == 0 {
        (c * 4, r * 4, n * 4)
    } else {
        (c * 2, r * 2, n * 2)
    }
}

/// The `w` × `w` samples of `plane` at `x`, `y`, by rows.
fn block(plane: &Plane, x: usize, y: usize, w: usize) -> Vec<i32> {
    let mut out = Vec::with_capacity(w * w);
    for i in 0..w {
        out.extend(plane.row(x, y + i, w).iter().map(|&s| i32::from(s)));
    }
    out.resize(w * w, 0);
    out
}

fn empty() -> Trial {
    Trial {
        levels: Vec::new(),
        recon: Vec::new(),
        cost: f64::MAX,
    }
}

/// A guess at the bits a mode takes.
fn mode_bits(m: u8) -> f64 {
    match m {
        mode::DC => 1.5,
        mode::V | mode::H | mode::SMOOTH | mode::PAETH => 3.5,
        _ => 5.0,
    }
}
