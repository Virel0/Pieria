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
//! The fast presets decide each square once instead: `fast` in inter frames, `key` in key
//! frames.

mod coarse;
mod fast;
pub(crate) mod inter;
mod intra;
mod key;
pub(crate) mod retry;
pub(crate) use coarse::REACH;
pub(crate) use fast::{LIVE_REFINE, LIVE_WELL, candidate, vector};
pub(crate) use inter::INTER_BITS;

use crate::forward::Forward;
use crate::frame::{Decoded, Entry, Node, SB4, TileState};
use crate::inter::Reference;
use crate::plane::Plane;
use crate::predict::Place;
use crate::preset::Effort;
use crate::quant::{Quantizer, estimate_bits};
use crate::simd;
use crate::tables::tx_type::DCT_DCT;
use crate::transform::{inverse_2d_alone, inverse_2d_first};

/// Lagrange multiplier per squared sample step: with the quantizer's step in samples `Δ`
/// (an AC step over 8, for every square transform size), a bit is worth `LAMBDA · Δ²` of
/// squared error.
const LAMBDA: f64 = 0.13;
/// What [`crate::Preset::LIVE`] multiplies the multiplier by: measured on film against
/// another encoder, by bytes at equal VMAF and SSIM, where the multiplier above was
/// measured on synthetic clips by bytes at equal PSNR.
pub(crate) const LIVE_LAMBDA: f64 = 0.5;

/// The Lagrange multiplier of a frame at `quantizer`: what a bit is worth in squared error.
pub(crate) fn lambda(quantizer: &Quantizer) -> f64 {
    let step = f64::from(quantizer.ac()) / 8.0;
    LAMBDA * step * step
}

/// The result of coding one transform block one way.
struct Trial {
    levels: Vec<i32>,
    recon: Vec<u16>,
    cost: f64,
}

/// Vectors a trial works in, kept from one trial to the next: each is sized by the trial
/// that uses it, which writes all of it before reading any, so what it holds between trials
/// is never read.
#[derive(Default)]
struct Scratch {
    residual: Vec<i32>,
    coefficients: Vec<f64>,
    dequant: Vec<i32>,
    inverse: Vec<i32>,
    forward: crate::forward::Room,
    /// Room for an inter prediction's two passes.
    inter: crate::inter::Room,
    /// A block's source samples, by plane, while it is decided.
    sources: [Vec<u16>; 3],
    /// The vectors of the last block's predictions, for the next block's.
    preds: [Vec<u16>; 3],
    /// The vectors the coarse search gives each quarter of the superblock in hand.
    quarters: [crate::frame::Mv; 4],
    /// Whether it gave any.
    coarse: bool,
    /// The luma samples of the superblock in hand, each in a byte, for a picture of 8 bits
    /// searched the fast way; empty otherwise.
    bytes: Vec<u8>,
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
    /// How the quick DCT's coefficients become levels, where it is used.
    steps: crate::forward::Steps,
    /// Room for a trial's working.
    scratch: Scratch,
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
            steps: Default::default(),
            scratch: Scratch::default(),
        }
    }

    /// The search trying what `effort` says.
    pub(crate) fn with_effort(mut self, effort: Effort) -> Self {
        if effort.live && !self.effort.live {
            self.lambda *= LIVE_LAMBDA;
            let rules = |tx| self.quantizer.rules(tx, self.lambda);
            self.steps = crate::forward::Steps::new(rules);
        }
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
            Some(_) => self.partition(r, c, 4).0,
            None if self.effort.fast => self.key_superblock(r, c),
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

    /// Codes the transform block at `x`, `y` of `plane` from `pred` one way.
    #[allow(clippy::too_many_arguments, reason = "one trial's inputs, all needed")]
    fn trial(
        &mut self,
        plane: usize,
        x: usize,
        y: usize,
        tx: usize,
        kind: u8,
        pred: &[u16],
        source: &[u16],
    ) -> Trial {
        let n = pred.len();
        let quick = self.forward.quicker().filter(|_| self.effort.live);
        if let (Some(quick), DCT_DCT, true) = (quick, kind, self.coefficients) {
            return self.quick_trial(quick, (plane, x, y, tx), pred, source);
        }
        let mut room = std::mem::take(&mut self.scratch);
        room.residual.clear();
        let differences = source.iter().zip(pred);
        room.residual
            .extend(differences.map(|(&s, &p)| i32::from(s) - i32::from(p)));
        // The transforms write every value of a block they hold whole, so what the trial
        // before left in their outputs needs no clearing.
        let whole = tx < 4 && n == (4usize << tx) * (4usize << tx);
        sized(&mut room.coefficients, n, whole);
        let (residual, coefficients) = (&room.residual, &mut room.coefficients);
        self.forward
            .transform_in(residual, tx, kind, coefficients, &mut room.forward);
        let mut levels = vec![0; n];
        let quantizer = &self.quantizer;
        let mut eob = match self.effort.live {
            true => match quantizer.extent(coefficients, tx) {
                0 => 0,
                used => {
                    quantizer.quantize_first(coefficients, (tx, used), self.lambda, &mut levels)
                }
            },
            false => quantizer.quantize_trimmed(coefficients, tx, self.lambda, &mut levels),
        };
        if !self.coefficients {
            levels.fill(0);
            eob = 0;
        }
        self.scratch = room;
        let rows = 4 << tx;
        self.tried((plane, x, y, tx), kind, (pred, source), (levels, eob, rows))
    }

    /// [`Search::trial`] with the DCT both ways, the levels made by `quick` straight from
    /// the samples.
    fn quick_trial(
        &mut self,
        quick: &crate::forward::Quick,
        (plane, x, y, tx): (usize, usize, usize, usize),
        pred: &[u16],
        source: &[u16],
    ) -> Trial {
        let mut levels = vec![0; pred.len()];
        let room = &mut self.scratch.forward;
        let made = quick.levels((source, pred), tx, &self.steps, &mut levels, room);
        let levels = (levels, made.end, made.rows);
        self.tried((plane, x, y, tx), DCT_DCT, (pred, source), levels)
    }

    /// The trial of the transform block at `x`, `y` of `plane` whose levels are `levels`,
    /// ending at `eob` and all zero past their first `rows` rows: reconstructed as the
    /// decoder will, and its cost.
    fn tried(
        &mut self,
        (plane, x, y, tx): (usize, usize, usize, usize),
        kind: u8,
        (pred, source): (&[u16], &[u16]),
        (mut levels, mut eob, rows): (Vec<i32>, usize, usize),
    ) -> Trial {
        let n = pred.len();
        let whole = tx < 4 && n == (4usize << tx) * (4usize << tx);
        let mut recon = pred.to_vec();
        if eob > 0 {
            let room = &mut self.scratch;
            held(&mut room.dequant, n, whole);
            held(&mut room.inverse, n, whole);
            let dequant = room.dequant.get_mut(..n).unwrap_or(&mut []);
            let inverse = room.inverse.get_mut(..n).unwrap_or(&mut []);
            // Only the rows that hold levels are read, in eights.
            let used = (rows.next_multiple_of(8) * (4 << tx)).min(n);
            if let (Some(some), Some(into)) = (levels.get(..used), dequant.get_mut(..used)) {
                self.quantizer.dequantize(some, tx, into);
            }
            let depth = self.frame.bit_depth;
            // A block of one level, the first, takes two transforms of one row.
            let inverted = match (eob, kind, dequant.first()) {
                (1, DCT_DCT, Some(&first)) if whole => inverse_2d_alone(first, tx, depth, inverse),
                _ => inverse_2d_first(dequant, (tx, rows), kind, depth, inverse),
            };
            if inverted {
                let max = (1i32 << self.frame.bit_depth) - 1;
                for (r, d) in recon.iter_mut().zip(&*inverse) {
                    *r = (i32::from(*r) + d).clamp(0, max) as u16;
                }
            } else {
                // Coefficients whose inverse transform leaves the ranges 7.13.2 requires
                // aren't sent: the block is coded without them, as its prediction.
                levels.fill(0);
                eob = 0;
            }
        }
        let distortion = self.distortion(plane, x, y, &recon, source);
        let cost = distortion + self.lambda * estimate_bits(&levels, tx, eob);
        Trial {
            levels,
            recon,
            cost,
        }
    }

    /// The squared error of `recon` against `source`, square blocks of `plane` at `x`, `y`,
    /// over the samples inside the visible frame.
    fn distortion(&self, plane: usize, x: usize, y: usize, recon: &[u16], source: &[u16]) -> f64 {
        let w = recon.len().isqrt();
        let (vw, vh) = self.frame.visible(plane);
        if x + w <= vw && y + w <= vh {
            return simd::rows::sse(recon, source) as f64;
        }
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
            distortion += simd::rows::sse(rs, ss) as f64;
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
    fn apply(&mut self, plane: usize, x: usize, y: usize, w: usize, recon: &[u16]) {
        if let Some(p) = self.frame.recon.get_mut(plane) {
            for (i, line) in recon.chunks(w).enumerate() {
                let row = p.row_mut(x, y + i, w);
                let held = row.len().min(line.len());
                if let (Some(row), Some(line)) = (row.get_mut(..held), line.get(..held)) {
                    row.copy_from_slice(line);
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
fn block(plane: &Plane, x: usize, y: usize, w: usize) -> Vec<u16> {
    let mut out = Vec::new();
    block_into(plane, x, y, w, &mut out);
    out
}

/// [`block`]'s samples in place of what `out` holds.
fn block_into(plane: &Plane, x: usize, y: usize, w: usize, out: &mut Vec<u16>) {
    out.clear();
    out.reserve(w * w);
    for i in 0..w {
        out.extend_from_slice(plane.row(x, y + i, w));
    }
    out.resize(w * w, 0);
}

/// `v` with `n` values or more: the first `n` zeros, or if `kept` whatever they held, with
/// zeros in those it didn't have. It is never made smaller, so that a block of another size
/// doesn't have it filled again.
fn held<T: Clone + Default>(v: &mut Vec<T>, n: usize, kept: bool) {
    if !kept {
        v.clear();
    }
    if v.len() < n {
        v.resize(n, T::default());
    }
}

/// `v` with `n` values: zeros, or if `kept` whatever it held in those it already had.
fn sized<T: Clone + Default>(v: &mut Vec<T>, n: usize, kept: bool) {
    if !kept {
        v.clear();
    }
    v.resize(n, T::default());
}

fn empty() -> Trial {
    Trial {
        levels: Vec::new(),
        recon: Vec::new(),
        cost: f64::MAX,
    }
}
