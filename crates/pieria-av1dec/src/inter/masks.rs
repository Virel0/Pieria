//! The masks two predictions are blended by (7.11.3.11 to 7.11.3.15): wedges, the weights of
//! an inter-intra prediction, weights from the difference of the predictions, and the
//! weights that follow from how far each reference frame is.

use pieria_av1_tables::{
    II_WEIGHTS_1D, QUANT_DIST_LOOKUP, QUANT_DIST_WEIGHT, WEDGE_BITS, WEDGE_CODEBOOK,
    WEDGE_MASTER_OBLIQUE_EVEN, WEDGE_MASTER_OBLIQUE_ODD, WEDGE_MASTER_VERTICAL,
};

use super::{InterCall, MAX_SIDE, Rounding};
use crate::block::compound;
use crate::consts::{bh4, block_height, block_width, bw4};
use crate::frame::FrameCtx;
use crate::painter::Painter;
use crate::picture::of_either;
use crate::plane::Sample;
use crate::tape::Plan;
use crate::tools::Tool;
use crate::util::{at, idx, put, round2};

/// `MASK_MASTER_SIZE` and `MAX_FRAME_DISTANCE`.
const MASTER: usize = 64;
const MAX_FRAME_DISTANCE: i32 = 31;
/// Wedge directions.
const HORIZONTAL: usize = 0;
const VERTICAL: usize = 1;
const OBLIQUE27: usize = 2;
const OBLIQUE63: usize = 3;
const OBLIQUE117: usize = 4;
const OBLIQUE153: usize = 5;

/// `MasterMask`: for each wedge direction, a 64 by 64 mask.
#[derive(Debug, Clone)]
pub(crate) struct WedgeMasks {
    master: Vec<u8>,
}

impl Default for WedgeMasks {
    fn default() -> Self {
        Self::new()
    }
}

impl WedgeMasks {
    /// The first part of `initialise_wedge_mask_table( )`: the master masks.
    pub(crate) fn new() -> Self {
        let mut master = vec![0u8; 6 * MASTER * MASTER];
        let place = |dir: usize, i: usize, j: usize| (dir * MASTER + i) * MASTER + j;
        for j in 0..MASTER {
            let mut shift = (MASTER / 4) as i32;
            for i in (0..MASTER).step_by(2) {
                let clip = |v: i32| v.clamp(0, MASTER as i32 - 1) as usize;
                let even = at(&WEDGE_MASTER_OBLIQUE_EVEN, clip(j as i32 - shift));
                shift -= 1;
                let odd = at(&WEDGE_MASTER_OBLIQUE_ODD, clip(j as i32 - shift));
                put(&mut master, place(OBLIQUE63, i, j), even);
                put(&mut master, place(OBLIQUE63, i + 1, j), odd);
                let vertical = at(&WEDGE_MASTER_VERTICAL, j);
                put(&mut master, place(VERTICAL, i, j), vertical);
                put(&mut master, place(VERTICAL, i + 1, j), vertical);
            }
        }
        for i in 0..MASTER {
            for j in 0..MASTER {
                let msk = at(&master, place(OBLIQUE63, i, j));
                put(&mut master, place(OBLIQUE27, j, i), msk);
                put(&mut master, place(OBLIQUE117, i, MASTER - 1 - j), 64 - msk);
                put(&mut master, place(OBLIQUE153, MASTER - 1 - j, i), 64 - msk);
                let vertical = at(&master, place(VERTICAL, i, j));
                put(&mut master, place(HORIZONTAL, j, i), vertical);
            }
        }
        Self { master }
    }

    /// `WedgeMasks[ size ][ sign ][ wedge ]`, written to `mask` a row of [`MAX_SIDE`] entries
    /// after another: the second part of `initialise_wedge_mask_table( )`, for one mask.
    pub(crate) fn fill(&self, size: usize, sign: bool, wedge: usize, mask: &mut [u8]) {
        let (w, h) = (block_width(size), block_height(size));
        let shape = match bh4(size).cmp(&bw4(size)) {
            std::cmp::Ordering::Greater => 0,
            std::cmp::Ordering::Less => 1,
            std::cmp::Ordering::Equal => 2,
        };
        let code = |part: usize| idx(&WEDGE_CODEBOOK, (shape * 16 + wedge.min(15)) * 3 + part);
        let dir = code(0);
        let xoff = (MASTER / 2).saturating_sub((code(1) * w) >> 3);
        let yoff = (MASTER / 2).saturating_sub((code(2) * h) >> 3);
        let master = |i: usize, j: usize| {
            u32::from(at(
                &self.master,
                (dir * MASTER + yoff + i) * MASTER + xoff + j,
            ))
        };
        let sum: u32 =
            (0..w).map(|i| master(0, i)).sum::<u32>() + (1..h).map(|i| master(i, 0)).sum::<u32>();
        let n = (w + h - 1) as u32;
        let flip_sign = (sum + n / 2) / n < 32;
        for i in 0..h {
            for j in 0..w {
                let value = master(i, j) as u8;
                put(
                    mask,
                    i * MAX_SIDE + j,
                    if sign == flip_sign { value } else { 64 - value },
                );
            }
        }
    }
}

impl FrameCtx<'_> {
    /// The distance weights process: `FwdWeight` and `BckWeight` for a block predicting from
    /// `ref_frame`.
    pub(crate) fn distance_weights(&self, ref_frame: [i8; 2]) -> [i32; 2] {
        let dist = ref_frame.map(|r| self.distance_to(r).abs().clamp(0, MAX_FRAME_DISTANCE));
        let (d0, d1) = (dist[1], dist[0]);
        let order = usize::from(d0 <= d1);
        let weight = |i: usize, which: usize| i32::from(at(&QUANT_DIST_WEIGHT, i * 2 + which));
        let row = if d0 == 0 || d1 == 0 {
            3
        } else {
            (0..3)
                .find(|&i| {
                    let (c0, c1) = (weight(i, order), weight(i, 1 - order));
                    if order == 1 {
                        d0 * c0 > d1 * c1
                    } else {
                        d0 * c0 < d1 * c1
                    }
                })
                .unwrap_or(3)
        };
        let look = |which: usize| i32::from(at(&QUANT_DIST_LOOKUP, row * 2 + which));
        [look(order), look(1 - order)]
    }
}

impl Painter<'_> {
    /// Prepares `Mask` for a block whose two predictions are blended by one.
    pub(super) fn prepare_mask(
        &mut self,
        b: &Plan,
        call: &InterCall,
        preds: &[Vec<i16>; 2],
        n: usize,
        rounding: Rounding,
    ) {
        let (w, h) = (call.w, call.h);
        let mut mask = std::mem::take(&mut self.with.mask);
        match b.compound_type {
            compound::WEDGE if call.plane == 0 => {
                let size = b.size();
                self.tools.hit(Tool::Wedge);
                if at(&WEDGE_BITS, size) > 0 {
                    self.with
                        .wedges
                        .fill(size, b.wedge_sign, b.wedge_index.into(), &mut mask);
                }
            }
            compound::INTRA => {
                let scale = MAX_SIDE / w.max(h).max(1);
                for i in 0..h {
                    for j in 0..w {
                        let value = match b.interintra_mode {
                            1 => at(&II_WEIGHTS_1D, i * scale),
                            2 => at(&II_WEIGHTS_1D, j * scale),
                            3 => at(&II_WEIGHTS_1D, i.min(j) * scale),
                            _ => 32,
                        };
                        put(&mut mask, i * MAX_SIDE + j, value);
                    }
                }
            }
            compound::DIFFWTD if call.plane == 0 => {
                self.tools.hit(Tool::DiffWeighted);
                let shift = (self.f.bit_depth - 8) + rounding.post;
                let [first, second] = preds;
                for (k, (&a, &c)) in first.iter().zip(second).take(n).enumerate() {
                    let diff = round2((i32::from(a) - i32::from(c)).abs(), shift);
                    let m = (38 + diff / 16).clamp(0, 64) as u8;
                    put(
                        &mut mask,
                        (k / w) * MAX_SIDE + k % w,
                        if b.mask_type { 64 - m } else { m },
                    );
                }
            }
            _ => {}
        }
        self.with.mask = mask;
    }

    /// The mask blend process.
    pub(super) fn mask_blend(
        &mut self,
        b: &Plan,
        call: &InterCall,
        preds: &[Vec<i16>; 2],
        rounding: Rounding,
        interintra: bool,
    ) {
        let (sub_x, sub_y) = self.f.sub(call.plane);
        let depth = self.f.bit_depth;
        // The weights are the plane's own for an inter-intra prediction's smooth masks, and
        // the luma plane's otherwise.
        let own = (sub_x == 0 && sub_y == 0) || (interintra && !b.wedge_interintra);
        let [first, second] = preds;
        let max = (1 << depth) - 1;
        let mut weights = [0u8; MAX_SIDE];
        let (down, across) = if own { (0, 0) } else { (sub_y, sub_x) };
        of_either!(&mut *self.picture, p => {
            let preds = first.chunks_exact(call.w).zip(second.chunks_exact(call.w));
            for (y, (to, (p0, p1))) in p.block(call).zip(preds).enumerate() {
                let line = |y: usize| self.with.mask.get(y * MAX_SIDE..).unwrap_or_default();
                weights_row(line(y << down), line((y << down) + down), across, &mut weights);
                let samples = to.iter_mut().zip(&weights).zip(p0.iter().zip(p1));
                if interintra {
                    for ((out, &m), (&p0, _)) in samples {
                        let (m, pred0) = (i32::from(m), i32::from(p0).max(0).min(max));
                        let own = Into::<i32>::into(*out);
                        *out = Sample::new((m * own + (64 - m) * pred0 + 32) >> 6);
                    }
                } else {
                    let shift = 6 + rounding.post;
                    let start = (1 << (shift - 1)) + 64 * rounding.bias;
                    for ((out, &m), (&p0, &p1)) in samples {
                        let m = i32::from(m);
                        let sum = m * i32::from(p0) + (64 - m) * i32::from(p1) + start;
                        *out = Sample::new((sum >> shift).max(0).min(max));
                    }
                }
            }
        });
    }
}

/// The weights of a row of a plane from those of luma: the mean of the two by two (or two
/// across, or two down) over each sample. `line` and `below` are the mask's rows, the same one
/// where the plane isn't subsampled down, and `across` is 1 where it is subsampled across.
fn weights_row(line: &[u8], below: &[u8], across: usize, out: &mut [u8; MAX_SIDE]) {
    if across == 0 {
        for (out, (&a, &b)) in out.iter_mut().zip(line.iter().zip(below)) {
            *out = (a + b + 1) >> 1;
        }
    } else {
        let pairs = line.as_chunks().0.iter().zip(below.as_chunks().0);
        for (out, (&[a, b], &[c, d])) in out.iter_mut().zip(pairs) {
            *out = ((u16::from(a + b) + u16::from(c + d) + 2) >> 2) as u8;
        }
    }
}

#[cfg(test)]
#[path = "masks_tests.rs"]
mod tests;
