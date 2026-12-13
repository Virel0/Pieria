//! Direct prediction in B slices (ITU-T H.264, 8.4.1.2): spatial, from the neighbours'
//! references and vectors and whether the co-located block stands still, and temporal, the
//! co-located block's vector scaled by the pictures' distances.

use crate::mvpred::{self, Part, Rule};
use crate::picture::Current;
use crate::slice::Slice;
use crate::weights::dist_scale_factor;

/// A block's motion: its reference index in each list (−1 for a list not used) and vectors.
pub(crate) type BlockMotion = ([i8; 2], [[i32; 2]; 2]);

/// What spatial direct prediction works out once per macroblock (8.4.1.2.2): the reference
/// index of each list and its predicted vector, or None for direct zero prediction.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Spatial {
    refs: [i8; 2],
    mvp: [[i32; 2]; 2],
    zero: bool,
}

/// `MinPositive` (8-186).
fn min_positive(x: i8, y: i8) -> i8 {
    if x >= 0 && y >= 0 { x.min(y) } else { x.max(y) }
}

/// The references and predictions of spatial direct prediction for macroblock `mb`, whose
/// top-left 4x4 block is (`x`, `y`) in the grid.
pub(crate) fn spatial(s: &Slice<'_>, pic: &Current, mb: usize, x: usize, y: usize) -> Spatial {
    let part = Part {
        x,
        y,
        w: 4,
        before: 0,
    };
    let mut refs = [-1i8; 2];
    let mut mvp = [[0; 2]; 2];
    let mut neighbours = [[None; 3]; 2];
    for list in 0..2 {
        let n = mvpred::abc(pic, (mb, s.num), list, part);
        let r = n
            .iter()
            .map(|n| n.map_or(-1, |(r, _)| r))
            .fold(
                -1,
                |acc, r| {
                    if acc == -1 { r } else { min_positive(acc, r) }
                },
            );
        if let (Some(slot), Some(store)) = (refs.get_mut(list), neighbours.get_mut(list)) {
            *slot = r;
            *store = n;
        }
    }
    let zero = refs[0] < 0 && refs[1] < 0;
    if zero {
        return Spatial {
            refs: [0, 0],
            mvp,
            zero,
        };
    }
    for list in 0..2 {
        let r = refs.get(list).copied().unwrap_or(-1);
        if r >= 0
            && let (Some(out), Some(n)) = (mvp.get_mut(list), neighbours.get(list))
        {
            *out = mvpred::predict(*n, r, Rule::Median);
        }
    }
    Spatial { refs, mvp, zero }
}

/// The co-located block of 4x4 block (`x`, `y`) of the grid (8.4.1.2.1) in `RefPicList1[0]`:
/// its vector, reference index and the picture that refers to, or a zero vector and −1 where
/// it is intra.
fn colocated(s: &Slice<'_>, pic: &Current, x: usize, y: usize) -> ([i32; 2], i8, i32) {
    let Some(col) = s.reference(1, 0) else {
        return ([0, 0], -1, -1);
    };
    let m = &col.frame.motion;
    let b8 = (y / 2) * pic.mbs_x * 2 + x / 2;
    let refs = m.refs.get(b8).copied().unwrap_or([-1, -1]);
    let pics = m.pics.get(b8).copied().unwrap_or([-1, -1]);
    let list = match refs {
        [r, _] if r >= 0 => 0,
        [_, r] if r >= 0 => 1,
        _ => return ([0, 0], -1, -1),
    };
    let mv =
        m.mv.get(y * pic.w4() + x)
            .and_then(|m| m.get(list))
            .map_or([0, 0], |v| [i32::from(v[0]), i32::from(v[1])]);
    (
        mv,
        refs.get(list).copied().unwrap_or(-1),
        pics.get(list).copied().unwrap_or(-1),
    )
}

/// The 4x4 block whose co-located block decides for block (`x`, `y`): itself, or with
/// `direct_8x8_inference_flag` the corner of its macroblock in the same 8x8 block (8-189).
fn source(s: &Slice<'_>, x: usize, y: usize) -> (usize, usize) {
    if !s.direct_8x8_inference {
        return (x, y);
    }
    let corner = |v: usize| (v & !3) + if v % 4 >= 2 { 3 } else { 0 };
    (corner(x), corner(y))
}

/// Spatial direct prediction's motion for 4x4 block (`x`, `y`), given `sp` of its macroblock.
pub(crate) fn spatial_block(
    s: &Slice<'_>,
    pic: &Current,
    sp: &Spatial,
    x: usize,
    y: usize,
) -> BlockMotion {
    if sp.zero {
        return ([0, 0], [[0, 0]; 2]);
    }
    let (cx, cy) = source(s, x, y);
    let short_term = s.reference(1, 0).is_some_and(|r| !r.long_term);
    let (mv_col, ref_col, _) = colocated(s, pic, cx, cy);
    let still = short_term && ref_col == 0 && mv_col[0].abs() <= 1 && mv_col[1].abs() <= 1;
    let mut mv = [[0; 2]; 2];
    for (list, out) in mv.iter_mut().enumerate() {
        let r = sp.refs.get(list).copied().unwrap_or(-1);
        if r > 0 || (r == 0 && !still) {
            *out = sp.mvp.get(list).copied().unwrap_or([0, 0]);
        }
    }
    (sp.refs, mv)
}

/// Temporal direct prediction's motion for 4x4 block (`x`, `y`) (8.4.1.2.3).
pub(crate) fn temporal_block(s: &Slice<'_>, pic: &Current, x: usize, y: usize) -> BlockMotion {
    let (cx, cy) = source(s, x, y);
    let (mv_col, ref_col, pic_col) = colocated(s, pic, cx, cy);
    let ref0 = if ref_col < 0 {
        0
    } else {
        s.refs
            .first()
            .and_then(|l| l.iter().position(|r| r.frame.id == pic_col))
            .and_then(|i| i8::try_from(i).ok())
            .unwrap_or(0)
    };
    let (Some(p0), Some(p1)) = (s.reference(0, ref0), s.reference(1, 0)) else {
        return ([ref0, 0], [mv_col, [0, 0]]);
    };
    let dsf = if p0.long_term {
        None
    } else {
        dist_scale_factor(s.poc, p0.poc, p1.poc)
    };
    let Some(dsf) = dsf else {
        return ([ref0, 0], [mv_col, [0, 0]]);
    };
    let scale = |v: i32| (dsf * v + 128) >> 8;
    let mv0 = [scale(mv_col[0]), scale(mv_col[1])];
    let mv1 = [mv0[0] - mv_col[0], mv0[1] - mv_col[1]];
    ([ref0, 0], [mv0, mv1])
}
