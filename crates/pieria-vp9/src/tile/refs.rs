//! A block's reference frames (6.4.17), with the contexts their symbols are read in (9.3.2).

use pieria_headers::vp9::SEG_LVL_REF_FRAME;

use super::Tile;
use crate::boolean::Bits;
use crate::compressed::{COMPOUND_REFERENCE, REFERENCE_MODE_SELECT};
use crate::grid::Mi;
use crate::util::{at, bump, bump_at};

/// `LAST_FRAME` and `GOLDEN_FRAME`.
const LAST: i8 = 1;
const GOLDEN: i8 = 2;

/// What a neighbouring block's reference frames say: `AboveRefFrame`, `AboveIntra` and
/// `AboveSingle`, or the same of the block to the left.
#[derive(Debug, Clone, Copy)]
struct Side {
    r: [i8; 2],
    intra: bool,
    single: bool,
}

impl Side {
    fn of(m: Mi) -> Self {
        Self {
            r: m.ref_frame,
            intra: m.ref_frame[0] <= 0,
            single: m.ref_frame[1] <= 0,
        }
    }

    /// Whether either of its reference frames is `frame`.
    fn has(&self, frame: i8) -> bool {
        self.r[0] == frame || self.r[1] == frame
    }
}

/// The context of `comp_mode`.
fn comp_mode_ctx(above: Option<Side>, left: Option<Side>, fixed: i8) -> usize {
    let is_fixed = |s: Side| usize::from(s.r[0] == fixed);
    match (above, left) {
        (Some(a), Some(l)) => {
            if a.single && l.single {
                is_fixed(a) ^ is_fixed(l)
            } else if a.single {
                2 + usize::from(a.r[0] == fixed || a.intra)
            } else if l.single {
                2 + usize::from(l.r[0] == fixed || l.intra)
            } else {
                4
            }
        }
        (Some(s), None) | (None, Some(s)) => {
            if s.single {
                is_fixed(s)
            } else {
                3
            }
        }
        (None, None) => 1,
    }
}

/// The context of `comp_ref`. `var_idx` is `VarRefIdx`.
fn comp_ref_ctx(
    above: Option<Side>,
    left: Option<Side>,
    refs: (i8, [i8; 2]),
    var_idx: usize,
) -> usize {
    let (fixed, var) = refs;
    let var_of = |s: Side| if s.single { s.r[0] } else { at(&s.r, var_idx) };
    let one = |s: Side| {
        if s.intra {
            2
        } else if s.single {
            3 * usize::from(s.r[0] != var[1])
        } else {
            4 * usize::from(at(&s.r, var_idx) != var[1])
        }
    };
    let (a, l) = match (above, left) {
        (Some(a), Some(l)) => (a, l),
        (Some(s), None) | (None, Some(s)) => return one(s),
        (None, None) => return 2,
    };
    if a.intra && l.intra {
        return 2;
    }
    if l.intra || a.intra {
        let inter = if l.intra { a } else { l };
        return 1 + 2 * usize::from(var_of(inter) != var[1]);
    }
    let (vrfa, vrfl) = (var_of(a), var_of(l));
    if vrfa == vrfl && var[1] == vrfa {
        0
    } else if l.single && a.single {
        if (vrfa == fixed && vrfl == var[0]) || (vrfl == fixed && vrfa == var[0]) {
            4
        } else if vrfa == vrfl {
            3
        } else {
            1
        }
    } else if l.single || a.single {
        let vrfc = if l.single { vrfa } else { vrfl };
        let rfs = if a.single { vrfa } else { vrfl };
        if vrfc == var[1] && rfs != var[1] {
            1
        } else if rfs == var[1] && vrfc != var[1] {
            2
        } else {
            4
        }
    } else if vrfa == vrfl {
        4
    } else {
        2
    }
}

/// The context of `single_ref_p1`.
fn single_ref_p1_ctx(above: Option<Side>, left: Option<Side>) -> usize {
    let one = |s: Side| {
        if s.intra {
            2
        } else if s.single {
            4 * usize::from(s.r[0] == LAST)
        } else {
            1 + usize::from(s.has(LAST))
        }
    };
    let (a, l) = match (above, left) {
        (Some(a), Some(l)) => (a, l),
        (Some(s), None) | (None, Some(s)) => return one(s),
        (None, None) => return 2,
    };
    if a.intra && l.intra {
        2
    } else if l.intra || a.intra {
        one(if l.intra { a } else { l })
    } else if a.single && l.single {
        2 * usize::from(a.r[0] == LAST) + 2 * usize::from(l.r[0] == LAST)
    } else if !a.single && !l.single {
        1 + usize::from(a.has(LAST) || l.has(LAST))
    } else {
        let (single, compound) = if a.single { (a, l) } else { (l, a) };
        if single.r[0] == LAST {
            3 + usize::from(compound.has(LAST))
        } else {
            usize::from(compound.has(LAST))
        }
    }
}

/// The context of `single_ref_p2`.
fn single_ref_p2_ctx(above: Option<Side>, left: Option<Side>) -> usize {
    let golden = |s: Side| usize::from(s.r[0] == GOLDEN);
    let one = |s: Side| {
        if s.intra || (s.r[0] == LAST && s.single) {
            2
        } else if s.single {
            4 * golden(s)
        } else {
            3 * usize::from(s.has(GOLDEN))
        }
    };
    // One side intra, the other `s`.
    let beside_intra = |s: Side| {
        if !s.single {
            1 + 2 * usize::from(s.has(GOLDEN))
        } else if s.r[0] == LAST {
            3
        } else {
            4 * golden(s)
        }
    };
    let (a, l) = match (above, left) {
        (Some(a), Some(l)) => (a, l),
        (Some(s), None) | (None, Some(s)) => return one(s),
        (None, None) => return 2,
    };
    if a.intra && l.intra {
        2
    } else if l.intra || a.intra {
        beside_intra(if l.intra { a } else { l })
    } else if a.single && l.single {
        match (a.r[0] == LAST, l.r[0] == LAST) {
            (true, true) => 3,
            (true, false) => 4 * golden(l),
            (false, true) => 4 * golden(a),
            (false, false) => 2 * golden(a) + 2 * golden(l),
        }
    } else if !a.single && !l.single {
        if a.r == l.r {
            3 * usize::from(a.has(GOLDEN))
        } else {
            2
        }
    } else {
        let (single, compound) = if a.single { (a, l) } else { (l, a) };
        match single.r[0] {
            GOLDEN => 3 + usize::from(compound.has(GOLDEN)),
            3 => usize::from(compound.has(GOLDEN)),
            _ => 1 + 2 * usize::from(compound.has(GOLDEN)),
        }
    }
}

impl<D: Bits> Tile<'_, D> {
    /// `read_ref_frames( )` (6.4.17).
    pub(super) fn read_ref_frames(&mut self) {
        let f = self.f;
        let segment = self.b.mi.segment_id;
        if f.seg_active(segment, SEG_LVL_REF_FRAME) {
            let frame = f.seg_data(segment, SEG_LVL_REF_FRAME).clamp(1, 3) as i8;
            self.b.mi.ref_frame = [frame, -1];
            return;
        }
        let (above, left) = (self.b.above.map(Side::of), self.b.left.map(Side::of));
        let m = &f.modes;
        let mut comp_mode = m.reference_mode;
        if comp_mode == REFERENCE_MODE_SELECT {
            let ctx = comp_mode_ctx(above, left, m.comp_fixed_ref);
            comp_mode = u8::from(self.d.read(at(&f.probs.comp_mode, ctx)));
            bump_at(&mut self.counts.comp_mode, ctx, usize::from(comp_mode));
        }
        if comp_mode == COMPOUND_REFERENCE {
            let bias = f.hdr.ref_frame_sign_bias;
            let fix_idx = usize::from(at(&bias, m.comp_fixed_ref.max(0) as usize));
            let refs = (m.comp_fixed_ref, m.comp_var_ref);
            let ctx = comp_ref_ctx(above, left, refs, 1 - fix_idx);
            let comp_ref = usize::from(self.d.read(at(&f.probs.comp_ref, ctx)));
            bump_at(&mut self.counts.comp_ref, ctx, comp_ref);
            let var = at(&m.comp_var_ref, comp_ref);
            self.b.mi.ref_frame = if fix_idx == 0 {
                [m.comp_fixed_ref, var]
            } else {
                [var, m.comp_fixed_ref]
            };
            return;
        }
        let ctx = single_ref_p1_ctx(above, left);
        let p1 = self
            .d
            .read(f.probs.single_ref.get(ctx).map_or(128, |p| p[0]));
        if let Some(counts) = self.counts.single_ref.get_mut(ctx) {
            bump(&mut counts[0], usize::from(p1));
        }
        let mut frame = LAST;
        if p1 {
            let ctx = single_ref_p2_ctx(above, left);
            let p2 = self
                .d
                .read(f.probs.single_ref.get(ctx).map_or(128, |p| p[1]));
            if let Some(counts) = self.counts.single_ref.get_mut(ctx) {
                bump(&mut counts[1], usize::from(p2));
            }
            frame = if p2 { 3 } else { GOLDEN };
        }
        self.b.mi.ref_frame = [frame, -1];
    }
}
