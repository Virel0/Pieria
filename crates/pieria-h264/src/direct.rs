//! Direct prediction in B slices (ITU-T H.264, 8.4.1.2): spatial, from the neighbours'
//! references and vectors and whether the co-located block stands still, and temporal, the
//! co-located block's vector scaled by the pictures' distances.

use pieria_headers::h264::Structure;

use crate::frame::Frame;
use crate::mvpred::{self, Part, Rule};
use crate::picture::{Current, Layout};
use crate::slice::Slice;
use crate::store::{Samples, key};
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
pub(crate) fn spatial<L: Layout>(
    s: &Slice<'_>,
    pic: &Current,
    mb: usize,
    x: usize,
    y: usize,
) -> Spatial {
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
        let n = mvpred::abc::<L>(pic, (mb, s.num), list, part);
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

/// How the co-located block's vertical vector and reference relate to the current
/// macroblock's (`vertMvScale`, table 8-8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scale {
    OneToOne,
    /// A frame's block predicting a field's.
    FrmToFld,
    /// A field's block predicting a frame's.
    FldToFrm,
}

/// The picture holding the co-located macroblock (table 8-6), the macroblock's column and
/// grid row in it, `yM`, and how its vectors scale (table 8-8), for the luma row `y_col` of
/// macroblock `mb`. Frames and MBAFF frames keep each pair's top macroblock above its bottom
/// one in their grids, so a frame decoded as one is read the same way whether it was MBAFF.
fn col_place<'a, L: Layout>(
    s: &Slice<'a>,
    pic: &Current,
    mb: usize,
    y_col: usize,
) -> Option<(&'a Frame, (usize, usize), usize, Scale)> {
    let col = s.refs.get(1)?.first()?;
    let stored = col.frame;
    let (mx, my) = (mb % pic.mbs_x, mb / pic.mbs_x);
    // The field of a pair nearer the current picture in output order.
    let nearer = || {
        let distance = |p: i32| (i64::from(p) - i64::from(s.poc)).abs();
        let [top, bottom] = stored.pocs;
        distance(top) >= distance(bottom)
    };
    // Whether the pair of grid rows holding `row` of `f` is a field pair, once that pair is
    // finished.
    let field_pair = |f: &Frame, row: usize| {
        let pair = 2 * (row / 2);
        f.wait(pair + 2);
        f.field_mb(mx, pair)
    };
    let frm_to_fld = |f: &'a Frame, row: usize| {
        let pair = 2 * (row / 2);
        if field_pair(f, pair) {
            None
        } else {
            Some((f, (mx, pair + y_col / 8), (2 * y_col) % 16, Scale::FrmToFld))
        }
    };
    let field_pic = s.structure != Structure::Frame;
    let field_mb = L::PAIRS && pic.mb(mb).field;
    Some(match &stored.samples {
        Samples::Frame(f) if field_pic => {
            // A field of a frame: the pair of rows `2 * my`; a field pair of an MBAFF frame
            // gives its macroblock of the field's parity.
            let parity = usize::from(s.structure == Structure::Bottom);
            frm_to_fld(f, 2 * my).unwrap_or((f, (mx, 2 * my + parity), y_col, Scale::OneToOne))
        }
        Samples::Frame(f) if !L::PAIRS => (&**f, (mx, my), y_col, Scale::OneToOne),
        Samples::Frame(f) if field_mb => {
            frm_to_fld(f, my).unwrap_or((f, (mx, my), y_col, Scale::OneToOne))
        }
        Samples::Frame(f) if field_pair(f, my) => {
            let pair = 2 * (my / 2) + usize::from(nearer());
            let y_m = 8 * (my % 2) + 4 * (y_col / 8);
            (f, (mx, pair), y_m, Scale::FldToFrm)
        }
        Samples::Frame(f) => (&**f, (mx, my), y_col, Scale::OneToOne),
        Samples::Fields(_) if field_pic => {
            let f = stored.field(col.structure == Structure::Bottom)?;
            (f, (mx, my), y_col, Scale::OneToOne)
        }
        Samples::Fields(_) if field_mb => {
            let f = stored.field(my % 2 == 1)?;
            (f, (mx, my / 2), y_col, Scale::OneToOne)
        }
        Samples::Fields(_) => {
            let f = stored.field(nearer())?;
            // A frame's macroblock row `my` lies in the field's row `my / 2`; in an MBAFF
            // frame the pair's row, the macroblock's half of it given by `yM`.
            let y_m = 8 * (my % 2) + 4 * (y_col / 8);
            (f, (mx, my / 2), y_m, Scale::FldToFrm)
        }
    })
}

/// The co-located block (8.4.1.2.1) in `RefPicList1[0]` of the luma block at (`x_col`,
/// `y_col`) of macroblock `mb`: its vector, reference index and the picture that refers to
/// ([`crate::store::key`]), or a zero vector and −1 where it is intra, and how it scales.
fn colocated<L: Layout>(
    s: &Slice<'_>,
    pic: &Current,
    mb: usize,
    (x_col, y_col): (usize, usize),
) -> ([i32; 2], i8, i32, Scale) {
    let none = ([0, 0], -1, -1, Scale::OneToOne);
    let Some((col_pic, (mx, row), y_m, scale)) = col_place::<L>(s, pic, mb, y_col) else {
        return none;
    };
    // The co-located block's row of macroblocks must be finished.
    col_pic.wait(row + 1);
    let (x4, y4) = (mx * 4 + x_col / 4, row * 4 + y_m / 4);
    let (refs, pics) = col_pic.refs(x4 / 2, y4 / 2);
    let list = match refs {
        [r, _] if r >= 0 => 0,
        [_, r] if r >= 0 => 1,
        _ => return none,
    };
    let mv = col_pic
        .mv(x4, y4)
        .get(list)
        .map_or([0, 0], |v| [i32::from(v[0]), i32::from(v[1])]);
    (
        mv,
        refs.get(list).copied().unwrap_or(-1),
        pics.get(list).copied().unwrap_or(-1),
        scale,
    )
}

/// `MapColToList0` (8.4.1.2.3): the lowest index of the current list 0 naming the picture
/// `pic_col` the co-located block referred to: that picture, or its field of the current
/// picture's parity, or its frame, as `scale` says; for a field macroblock of an MBAFF frame,
/// the field index of the frame holding it. 0 where the list holds none of them.
fn map_col_to_list0(s: &Slice<'_>, pic_col: i32, scale: Scale) -> i8 {
    let id = pic_col >> 2;
    let find = |wanted: i32| {
        s.refs
            .first()
            .and_then(|l| l.iter().position(|r| r.key() == wanted))
    };
    let index = match (scale, s.mb_parity) {
        (Scale::OneToOne, Some(parity)) => find(key(id, Structure::Frame)).map(|i| {
            let other = (pic_col & 3 == 2) != parity;
            2 * i + usize::from(other)
        }),
        (Scale::OneToOne, None) => find(pic_col),
        (Scale::FrmToFld, Some(_)) => find(pic_col).map(|i| 2 * i),
        (Scale::FrmToFld, None) => find(key(id, s.structure)),
        (Scale::FldToFrm, _) => find(key(id, Structure::Frame)),
    };
    index.and_then(|i| i8::try_from(i).ok()).unwrap_or(0)
}

/// The luma place in its macroblock of the block whose co-located block decides for 4x4 block
/// (`bx`, `by`) of the macroblock: its own, or with `direct_8x8_inference_flag` the corner of
/// the macroblock in the same 8x8 block (`luma4x4BlkIdx` = 5 * `mbPartIdx`).
fn source(s: &Slice<'_>, bx: usize, by: usize) -> (usize, usize) {
    if !s.direct_8x8_inference {
        return (4 * bx, 4 * by);
    }
    let corner = |v: usize| if v >= 2 { 12 } else { 0 };
    (corner(bx), corner(by))
}

impl Spatial {
    /// The motion of a block whose co-located block stands still if `still` (8.4.1.2.2): the
    /// macroblock's references, and its predicted vectors but for a list whose reference is 0
    /// where the co-located block is still.
    pub(crate) fn motion(&self, still: bool) -> BlockMotion {
        if self.zero {
            return ([0, 0], [[0, 0]; 2]);
        }
        let mut mv = [[0; 2]; 2];
        for ((out, &r), mvp) in mv.iter_mut().zip(&self.refs).zip(&self.mvp) {
            if r > 0 || (r == 0 && !still) {
                *out = *mvp;
            }
        }
        (self.refs, mv)
    }
}

/// Whether the co-located block of each 8x8 block of macroblock `mb` stands still
/// (`colZeroFlag`, 8.4.1.2.2), for a macroblock predicted whole with
/// `direct_8x8_inference_flag`: asked once for the macroblock, and not at all where no list's
/// reference is 0, as only such a list's vector follows it. None where the co-located
/// macroblock isn't simply the one at this place of a frame decoded as one, read by a
/// frame's macroblock: [`spatial_block`] finds it then.
pub(crate) fn stills<L: Layout>(
    s: &Slice<'_>,
    pic: &Current,
    sp: &Spatial,
    mb: usize,
) -> Option<[bool; 4]> {
    let col = s.refs.get(1).and_then(|l| l.first());
    let asked = !sp.zero && sp.refs.contains(&0);
    let Some(col) = col.filter(|col| asked && !col.long_term) else {
        return Some([false; 4]);
    };
    if L::PAIRS || s.structure != Structure::Frame {
        return None;
    }
    let Samples::Frame(f) = &col.frame.samples else {
        return None;
    };
    let (mx, my) = (mb % pic.mbs_x, mb / pic.mbs_x);
    // The co-located macroblock's row must be finished.
    f.wait(my + 1);
    Some(std::array::from_fn(|b8| {
        // The macroblock's corner in the 8x8 block decides for it.
        let (x4, y4) = (mx * 4 + 3 * (b8 % 2), my * 4 + 3 * (b8 / 2));
        let (refs, _) = f.refs(x4 / 2, y4 / 2);
        let list = match refs {
            [r, _] if r >= 0 => 0,
            [_, r] if r >= 0 => 1,
            _ => return false,
        };
        let mv = f.mv(x4, y4).get(list).copied().unwrap_or_default();
        refs.get(list) == Some(&0) && mv.iter().all(|&v| (-1..=1).contains(&v))
    }))
}

/// Spatial direct prediction's motion for 4x4 block (`bx`, `by`) of macroblock `mb`, given
/// `sp` of the macroblock.
pub(crate) fn spatial_block<L: Layout>(
    s: &Slice<'_>,
    pic: &Current,
    sp: &Spatial,
    mb: usize,
    (bx, by): (usize, usize),
) -> BlockMotion {
    if sp.zero {
        return ([0, 0], [[0, 0]; 2]);
    }
    let short_term = s.reference(1, 0).is_some_and(|r| !r.long_term);
    let (mv_col, ref_col, _, _) = colocated::<L>(s, pic, mb, source(s, bx, by));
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

/// Temporal direct prediction's motion for 4x4 block (`bx`, `by`) of macroblock `mb`
/// (8.4.1.2.3).
pub(crate) fn temporal_block<L: Layout>(
    s: &Slice<'_>,
    pic: &Current,
    mb: usize,
    (bx, by): (usize, usize),
) -> BlockMotion {
    let (mut mv_col, ref_col, pic_col, scale) = colocated::<L>(s, pic, mb, source(s, bx, by));
    match scale {
        Scale::OneToOne => {}
        Scale::FrmToFld => mv_col[1] /= 2,
        Scale::FldToFrm => mv_col[1] *= 2,
    }
    let ref0 = if ref_col < 0 {
        0
    } else {
        map_col_to_list0(s, pic_col, scale)
    };
    let (Some(p0), Some(p1)) = (s.reference(0, ref0), s.reference(1, 0)) else {
        return ([ref0, 0], [mv_col, [0, 0]]);
    };
    let dsf = if p0.long_term {
        None
    } else {
        dist_scale_factor(s.mb_poc(), p0.poc, p1.poc)
    };
    let Some(dsf) = dsf else {
        return ([ref0, 0], [mv_col, [0, 0]]);
    };
    let scale = |v: i32| (dsf * v + 128) >> 8;
    let mv0 = [scale(mv_col[0]), scale(mv_col[1])];
    let mv1 = [mv0[0] - mv_col[0], mv0[1] - mv_col[1]];
    ([ref0, 0], [mv0, mv1])
}
