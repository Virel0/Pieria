//! Directional intra prediction (7.11.2.4) with the filtering and upsampling of its edges
//! (7.11.2.7 to 7.11.2.12).

use pieria_av1_tables::{DR_INTRA_DERIVATIVE, INTRA_EDGE_KERNEL, MODE_TO_ANGLE};

use super::{BEFORE, Call, EDGE, Edges};
use crate::consts::{mode, refs};
use crate::painter::Painter;
use crate::tape::Plan;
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

impl Painter<'_> {
    /// `get_filter_type( plane )`: whether a block above or left is predicted smoothly.
    fn filter_type(&self, b: &Plan, plane: usize) -> bool {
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
        let (avail_l, avail_u) = b.avail(plane);
        if avail_u {
            let (mut r, mut c) = (b.row() - 1, b.col());
            if plane > 0 {
                if sx && b.col() & 1 == 0 {
                    c += 1;
                }
                if sy && b.row() & 1 == 1 {
                    r -= 1;
                }
            }
            found |= smooth(r, c);
        }
        if avail_l {
            let (mut r, mut c) = (b.row(), b.col() - 1);
            if plane > 0 {
                if sx && b.col() & 1 == 1 {
                    c -= 1;
                }
                if sy && b.row() & 1 == 0 {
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
        b: &Plan,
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
                self.tools.hit_if(strength > 0, Tool::EdgeFilter);
            }
            if call.have_left {
                let strength = filter_strength(w, h, filter_type, angle - 180);
                let num = h.min(max[1] + 1 - call.y) + if angle > 180 { w } else { 0 } + 1;
                filter_edge(e.side(true), num, strength);
                self.tools.hit_if(strength > 0, Tool::EdgeFilter);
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
        self.tools.hit_if(up_above || up_left, Tool::EdgeUpsample);
        [u32::from(up_above), u32::from(up_left)]
    }

    /// The directional intra prediction process.
    pub(super) fn directional(
        &mut self,
        b: &Plan,
        call: &Call,
        e: &mut Edges,
        pred: &mut [u16],
        max: [usize; 2],
    ) {
        let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
        let delta = i32::from(at(&b.angle_delta, call.plane.min(1)));
        let angle = idx(&MODE_TO_ANGLE, call.mode) as i32 + delta * ANGLE_STEP;
        let [up_above, up_left] = if self.f.seq.enable_intra_edge_filter {
            self.prepare_edges(b, call, e, angle, max)
        } else {
            [0, 0]
        };
        let tools = &mut *self.tools;
        tools.hit_if(angle < 90, Tool::DirectionalAbove);
        tools.hit_if(angle > 90 && angle < 180, Tool::DirectionalBoth);
        tools.hit_if(angle > 180, Tool::DirectionalLeft);
        fill(e, pred, [w, h], angle, [up_above, up_left]);
    }
}

/// `DR_INTRA_DERIVATIVE` of an angle.
fn derivative(angle: i32) -> i32 {
    i32::from(at(&DR_INTRA_DERIVATIVE, angle.max(0) as usize))
}

/// Two samples of an edge blended by `shift` thirty-seconds of the way to the second.
#[inline(always)]
fn blend(a: u16, b: u16, shift: i32) -> u16 {
    round2(i32::from(a) * (32 - shift) + i32::from(b) * shift, 5) as u16
}

/// Blends each sample of `edge` with the one after it into `row`, every sample of the edge if
/// `up` is 0 and every other one if it is 1.
#[inline(always)]
fn along(row: &mut [u16], edge: &[u16], up: u32, shift: i32) {
    let after = edge.get(1..).unwrap_or_default();
    if up == 0 {
        for (p, (&a, &b)) in row.iter_mut().zip(edge.iter().zip(after)) {
            *p = blend(a, b, shift);
        }
    } else {
        let pairs = edge.iter().step_by(2).zip(after.iter().step_by(2));
        for (p, (&a, &b)) in row.iter_mut().zip(pairs) {
            *p = blend(a, b, shift);
        }
    }
}

/// The directional intra prediction process, from edges that are filtered and upsampled as
/// `up` says (`upsampleAbove`, `upsampleLeft`): the samples a row takes from the edge above lie
/// side by side there, so a row is worked out along it.
pub(super) fn fill(e: &Edges, pred: &mut [u16], [w, h]: [usize; 2], angle: i32, up: [u32; 2]) {
    let [up_above, up_left] = up;
    let rows = pred.chunks_exact_mut(w).take(h);
    if angle < 90 {
        let dx = derivative(angle);
        let max_base = (w + h - 1) << up_above;
        let above = e.above_from(0);
        let last = at(above, max_base);
        for (i, row) in rows.enumerate() {
            let at_row = (i as i32 + 1) * dx;
            let shift = ((at_row << up_above) >> 1) & 0x1F;
            let base = (at_row >> (6 - up_above)) as usize;
            // The places before `max_base`; the others take the sample there.
            let near = max_base.saturating_sub(base).div_ceil(1 << up_above).min(w);
            let (near, far) = row.split_at_mut(near);
            along(near, above.get(base..).unwrap_or_default(), up_above, shift);
            far.fill(last);
        }
    } else if angle > 90 && angle < 180 {
        let (dx, dy) = (derivative(180 - angle), derivative(angle - 90));
        // From two before the first sample, as far back as an upsampled edge is read.
        let above = e.above_from(-2);
        for (i, row) in rows.enumerate() {
            // A place's sample above lies `j << up_above` after that of the first, whose
            // shift it shares: `j << 6` adds nothing below the bits a place takes.
            let at_first = -(i as i32 + 1) * dx;
            let first = at_first >> (6 - up_above);
            let shift = ((at_first << up_above) >> 1) & 0x1F;
            // The places whose sample above lies before the edge's start take the left edge.
            let from_left = (-(1 << up_above) - first).max(0) as usize;
            let from_left = from_left.div_ceil(1 << up_above).min(w);
            let (left, right) = row.split_at_mut(from_left);
            for (j, p) in left.iter_mut().enumerate() {
                let at_left = ((i as i32) << 6) - (j as i32 + 1) * dy;
                let base = at_left >> (6 - up_left);
                let shift = ((at_left << up_left) >> 1) & 0x1F;
                *p = blend(e.left(base) as u16, e.left(base + 1) as u16, shift);
            }
            let base = first + ((from_left as i32) << up_above) + 2;
            let edge = above.get(base.max(0) as usize..).unwrap_or_default();
            along(right, edge, up_above, shift);
        }
    } else if angle > 180 {
        let dy = derivative(270 - angle);
        // Where each column's samples start in the left edge, and its shift.
        let mut columns = [(0usize, 0i32); 64];
        for (j, (base, shift)) in columns.iter_mut().enumerate().take(w) {
            let at_col = (j as i32 + 1) * dy;
            *base = (at_col >> (6 - up_left)) as usize;
            *shift = ((at_col << up_left) >> 1) & 0x1F;
        }
        let left = e.left_from(0);
        for (i, row) in rows.enumerate() {
            let left = left.get(i << up_left..).unwrap_or_default();
            for (p, &(base, shift)) in row.iter_mut().zip(&columns) {
                let pair = left.get(base..).and_then(|from| from.first_chunk::<2>());
                let [a, b] = pair.copied().unwrap_or_default();
                *p = blend(a, b, shift);
            }
        }
    } else if angle == 90 {
        let above = e.above_from(0).get(..w).unwrap_or_default();
        for row in rows {
            row.iter_mut().zip(above).for_each(|(p, &above)| *p = above);
        }
    } else {
        for (row, &left) in rows.zip(e.left_from(0)) {
            row.fill(left);
        }
    }
}
