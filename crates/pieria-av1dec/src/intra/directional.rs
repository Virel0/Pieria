//! Directional intra prediction (7.11.2.4) with the filtering and upsampling of its edges
//! (7.11.2.7 to 7.11.2.12).

use pieria_av1_tables::{DR_INTRA_DERIVATIVE, INTRA_EDGE_KERNEL, MODE_TO_ANGLE};

use super::{BEFORE, Call, EDGE, Edges};
use crate::block::Block;
use crate::consts::{mode, refs};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, clip1, idx, put, round2};

/// `ANGLE_STEP`.
const ANGLE_STEP: i32 = 3;

/// The intra edge filter strength selection process.
pub(super) fn filter_strength(w: usize, h: usize, filter_type: bool, delta: i32) -> usize {
    let d = delta.abs();
    let sum = w + h;
    let pick = |steps: &[(i32, usize)]| {
        steps
            .iter()
            .rev()
            .find(|&&(from, _)| d >= from)
            .map_or(0, |&(_, s)| s)
    };
    if !filter_type {
        match sum {
            0..=8 => pick(&[(56, 1)]),
            9..=16 => pick(&[(40, 1)]),
            17..=24 => pick(&[(8, 1), (16, 2), (32, 3)]),
            25..=32 => pick(&[(0, 1), (4, 2), (32, 3)]),
            _ => 3,
        }
    } else {
        match sum {
            0..=8 => pick(&[(40, 1), (64, 2)]),
            9..=16 => pick(&[(20, 1), (48, 2)]),
            17..=24 => pick(&[(4, 3)]),
            _ => 3,
        }
    }
}

/// The intra edge upsample selection process.
pub(super) fn use_upsample(w: usize, h: usize, filter_type: bool, delta: i32) -> bool {
    let d = delta.abs();
    if d <= 0 || d >= 40 {
        false
    } else if !filter_type {
        w + h <= 16
    } else {
        w + h <= 8
    }
}

/// The intra edge filter process over the `size` samples of `edge` from index -1.
pub(super) fn filter_edge(edge: &mut [u16; EDGE], size: usize, strength: usize) {
    if strength == 0 {
        return;
    }
    let before = *edge;
    let kernel = INTRA_EDGE_KERNEL
        .get((strength - 1) * 5..strength * 5)
        .unwrap_or_default();
    for i in 1..size {
        let mut s = 0u32;
        for (j, &tap) in kernel.iter().enumerate() {
            let k = (i + j).saturating_sub(2).min(size - 1);
            s += u32::from(tap) * u32::from(at(&before, BEFORE - 1 + k));
        }
        put(edge, BEFORE - 1 + i, ((s + 8) >> 4) as u16);
    }
}

/// The intra edge upsample process over the `num_px` samples of `edge`.
pub(super) fn upsample_edge(edge: &mut [u16; EDGE], num_px: usize, depth: u32) {
    let before = *edge;
    // dup[ i ] is buf[ i - 2 ], held at its ends.
    let dup = |i: usize| {
        let buf = (i as i32 - 2).clamp(-1, num_px as i32 - 1);
        i32::from(at(&before, (buf + BEFORE as i32) as usize))
    };
    put(edge, BEFORE - 2, dup(0) as u16);
    for i in 0..num_px {
        let s = -dup(i) + 9 * dup(i + 1) + 9 * dup(i + 2) - dup(i + 3);
        put(edge, BEFORE + 2 * i - 1, clip1(round2(s, 4), depth));
        put(edge, BEFORE + 2 * i, dup(i + 2) as u16);
    }
}

impl<S: Symbols> Tile<'_, S> {
    /// `get_filter_type( plane )`: whether a block above or left is predicted smoothly.
    fn filter_type(&self, b: &Block, plane: usize) -> bool {
        let smooth = |row: usize, col: usize| {
            let mi = self.mi(row, col);
            let mode = if plane == 0 {
                mi.y_mode
            } else if mi.ref_frame[0] > refs::INTRA {
                return false;
            } else {
                mi.uv_mode
            };
            matches!(
                usize::from(mode),
                mode::SMOOTH | mode::SMOOTH_V | mode::SMOOTH_H
            )
        };
        let (sx, sy) = (self.f.sub_x == 1, self.f.sub_y == 1);
        let mut found = false;
        if if plane == 0 {
            b.avail_u
        } else {
            b.avail_u_chroma
        } {
            let (mut r, mut c) = (b.row - 1, b.col);
            if plane > 0 {
                if sx && b.col & 1 == 0 {
                    c += 1;
                }
                if sy && b.row & 1 == 1 {
                    r -= 1;
                }
            }
            found |= smooth(r, c);
        }
        if if plane == 0 {
            b.avail_l
        } else {
            b.avail_l_chroma
        } {
            let (mut r, mut c) = (b.row, b.col - 1);
            if plane > 0 {
                if sx && b.col & 1 == 1 {
                    c -= 1;
                }
                if sy && b.row & 1 == 0 {
                    r += 1;
                }
            }
            found |= smooth(r, c);
        }
        found
    }

    /// The edges filtered and upsampled, as the directional process does before it predicts.
    /// Gives `upsampleAbove` and `upsampleLeft`.
    fn prepare_edges(
        &mut self,
        b: &Block,
        call: &Call,
        e: &mut Edges,
        angle: i32,
        max: [usize; 2],
    ) -> [u32; 2] {
        let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
        let depth = self.f.bit_depth;
        let filter_type = self.filter_type(b, call.plane);
        if angle != 90 && angle != 180 {
            if angle > 90 && angle < 180 && w + h >= 24 {
                let s = e.left(0) * 5 + e.above(-1) * 6 + e.above(0) * 5;
                let corner = round2(s, 4) as u16;
                put(&mut e.above, BEFORE - 1, corner);
                put(&mut e.left, BEFORE - 1, corner);
            }
            if call.have_above {
                let strength = filter_strength(w, h, filter_type, angle - 90);
                let num = w.min(max[0] + 1 - call.x) + if angle < 90 { h } else { 0 } + 1;
                filter_edge(e.side(false), num, strength);
                self.to.tools.hit_if(strength > 0, Tool::EdgeFilter);
            }
            if call.have_left {
                let strength = filter_strength(w, h, filter_type, angle - 180);
                let num = h.min(max[1] + 1 - call.y) + if angle > 180 { w } else { 0 } + 1;
                filter_edge(e.side(true), num, strength);
                self.to.tools.hit_if(strength > 0, Tool::EdgeFilter);
            }
        }
        let up_above = use_upsample(w, h, filter_type, angle - 90);
        if up_above {
            upsample_edge(e.side(false), w + if angle < 90 { h } else { 0 }, depth);
        }
        let up_left = use_upsample(w, h, filter_type, angle - 180);
        if up_left {
            upsample_edge(e.side(true), h + if angle > 180 { w } else { 0 }, depth);
        }
        self.to
            .tools
            .hit_if(up_above || up_left, Tool::EdgeUpsample);
        [u32::from(up_above), u32::from(up_left)]
    }

    /// The directional intra prediction process.
    pub(super) fn directional(
        &mut self,
        b: &Block,
        call: &Call,
        e: &mut Edges,
        pred: &mut [u16],
        max: [usize; 2],
    ) {
        let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
        let delta = if call.plane == 0 {
            b.angle_delta_y
        } else {
            b.angle_delta_uv
        };
        let angle = idx(&MODE_TO_ANGLE, call.mode) as i32 + delta * ANGLE_STEP;
        let [up_above, up_left] = if self.f.seq.enable_intra_edge_filter {
            self.prepare_edges(b, call, e, angle, max)
        } else {
            [0, 0]
        };
        let derivative = |a: i32| i32::from(at(&DR_INTRA_DERIVATIVE, a.max(0) as usize));
        let blend = |a: i32, b: i32, shift: i32| round2(a * (32 - shift) + b * shift, 5) as u16;
        let tools = &mut *self.to.tools;
        if angle < 90 {
            tools.hit(Tool::DirectionalAbove);
            let dx = derivative(angle);
            let max_base = ((w + h - 1) << up_above) as i32;
            for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
                let at_row = (i as i32 + 1) * dx;
                let shift = ((at_row << up_above) >> 1) & 0x1F;
                for (j, p) in row.iter_mut().enumerate() {
                    let base = (at_row >> (6 - up_above)) + ((j as i32) << up_above);
                    *p = if base < max_base {
                        blend(e.above(base), e.above(base + 1), shift)
                    } else {
                        e.above(max_base) as u16
                    };
                }
            }
        } else if angle > 90 && angle < 180 {
            tools.hit(Tool::DirectionalBoth);
            let (dx, dy) = (derivative(180 - angle), derivative(angle - 90));
            for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
                for (j, p) in row.iter_mut().enumerate() {
                    let (i, j) = (i as i32, j as i32);
                    let at_above = (j << 6) - (i + 1) * dx;
                    let base = at_above >> (6 - up_above);
                    *p = if base >= -(1 << up_above) {
                        let shift = ((at_above << up_above) >> 1) & 0x1F;
                        blend(e.above(base), e.above(base + 1), shift)
                    } else {
                        let at_left = (i << 6) - (j + 1) * dy;
                        let base = at_left >> (6 - up_left);
                        let shift = ((at_left << up_left) >> 1) & 0x1F;
                        blend(e.left(base), e.left(base + 1), shift)
                    };
                }
            }
        } else if angle > 180 {
            tools.hit(Tool::DirectionalLeft);
            let dy = derivative(270 - angle);
            for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
                for (j, p) in row.iter_mut().enumerate() {
                    let at_col = (j as i32 + 1) * dy;
                    let base = (at_col >> (6 - up_left)) + ((i as i32) << up_left);
                    let shift = ((at_col << up_left) >> 1) & 0x1F;
                    *p = blend(e.left(base), e.left(base + 1), shift);
                }
            }
        } else if angle == 90 {
            for (i, p) in pred.iter_mut().take(w * h).enumerate() {
                *p = e.above((i % w) as i32) as u16;
            }
        } else {
            for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
                row.fill(e.left(i as i32) as u16);
            }
        }
    }
}
