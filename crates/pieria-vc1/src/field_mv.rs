//! Motion vectors of interlaced field pictures (clause 10.3.5.4): the differentials of fields
//! with two references (figure 114), the predictors from the same and the opposite field
//! (figures 117 to 119 and 127), hybrid prediction (figure 120) and the vector they give
//! (10.3.5.4.4.1). Vectors are kept in the picture's own units, quarter or half samples, in
//! field lines.

use crate::bits::Bits;
use crate::block::Damaged;
use crate::mv::{median3, smod};
use crate::pic::Pic;
use crate::state::Mv;
use crate::vlc::Vlc;

/// A vector or a predictor, across and down.
type Vector = (i32, i32);

/// What `MVDATA`, `BLKMVDATA`, `BMV1` or `BMV2` codes in a field picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Diff {
    pub(crate) dx: i32,
    pub(crate) dy: i32,
    /// `predictor_flag`: the vector takes the predictor that isn't the dominant one.
    pub(crate) other: bool,
}

/// Reads a motion vector differential of a field with two references (figure 114) with
/// `table`; `extend` is `DMVRANGE`.
pub(crate) fn read_two_reference(
    bits: &mut Bits<'_>,
    table: &Vlc,
    mvrange: u8,
    extend: u8,
) -> Result<Diff, Damaged> {
    const K: [(u32, u32); 4] = [(9, 8), (10, 9), (12, 10), (13, 11)];
    const SIZE: [u32; 16] = [0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7];
    const OFFSET1: [i32; 9] = [0, 1, 2, 4, 8, 16, 32, 64, 128];
    const OFFSET2: [i32; 9] = [0, 1, 3, 7, 15, 31, 63, 127, 255];
    let index = table.read(bits).ok_or(Damaged)?;
    if index == 125 {
        let (kx, ky) = K.get(usize::from(mvrange)).copied().unwrap_or(K[0]);
        let (dx, dy) = (bits.read(kx) as i32, bits.read(ky) as i32);
        return Ok(Diff {
            dx,
            dy: (dy + (dy & 1)) >> 1,
            other: dy & 1 == 1,
        });
    }
    let (wide_x, wide_y) = (extend & 1 == 1, extend & 2 == 2);
    let signed = |val: i32, offset: i32| {
        let sign = -(val & 1);
        (sign ^ ((val >> 1) + offset)) - sign
    };
    let across = (index + 1) % 9;
    let dx = if across == 0 {
        0
    } else {
        let offsets = if wide_x { &OFFSET2 } else { &OFFSET1 };
        let val = bits.read(across + u32::from(wide_x)) as i32;
        signed(val, offsets.get(across as usize).copied().unwrap_or(0))
    };
    let down = ((index + 1) / 9) as usize;
    let dy = if down > 1 {
        let offsets = if wide_y { &OFFSET2 } else { &OFFSET1 };
        let size = SIZE.get(down + 2 * usize::from(wide_y)).copied();
        let val = bits.read(size.unwrap_or(0)) as i32;
        signed(val, offsets.get(down >> 1).copied().unwrap_or(0))
    } else {
        0
    };
    Ok(Diff {
        dx,
        dy,
        other: down & 1 == 1,
    })
}

/// How a vector into one field becomes a predictor into the other (figures 119 and 127):
/// one way by a plain factor, the other way by one of two factors by the vector's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scale {
    /// `SCALEOPP` or `SCALESAME`.
    plain: i32,
    /// `SCALESAME1` and `SCALESAME2`, or `SCALEOPP1` and `SCALEOPP2`.
    zoned: (i32, i32),
    /// `SCALEZONE1_X` and `SCALEZONE1_Y`.
    zone: (i32, i32),
    /// `ZONE1OFFSET_X` and `ZONE1OFFSET_Y`.
    offset: (i32, i32),
    /// Whether the plain factor gives the same field's predictor (figure 127), not the
    /// opposite field's.
    plain_to_same: bool,
}

/// One column of tables 113 to 115.
const fn column(v: [i32; 7], plain_to_same: bool) -> Scale {
    Scale {
        plain: v[0],
        zoned: (v[1], v[2]),
        zone: (v[3], v[4]),
        offset: (v[5], v[6]),
        plain_to_same,
    }
}

/// Table 113: the current field is its frame's first, by the reference frame distance.
const FIRST: [Scale; 4] = [
    column([128, 512, 219, 32, 8, 37, 10], false),
    column([192, 341, 236, 48, 12, 20, 5], false),
    column([213, 307, 242, 53, 13, 14, 4], false),
    column([224, 293, 245, 56, 14, 11, 3], false),
];

/// Table 114: the current field is the second.
const SECOND: [Scale; 4] = [
    column([128, 512, 219, 32, 8, 37, 10], false),
    column([64, 1024, 204, 16, 4, 52, 13], false),
    column([43, 1536, 200, 11, 3, 56, 14], false),
    column([32, 2048, 198, 8, 2, 58, 15], false),
];

/// Table 115: a first B field's backward vectors, by the backward reference frame distance.
const BACKWARD_FIRST: [Scale; 4] = [
    column([171, 384, 230, 43, 11, 26, 7], true),
    column([205, 320, 239, 51, 13, 17, 4], true),
    column([219, 299, 244, 55, 14, 12, 3], true),
    column([228, 288, 246, 57, 14, 10, 3], true),
];

impl Scale {
    /// The scaling of a field's forward vectors: `second` is whether the field is its frame's
    /// second, `distance` the reference frame distance.
    pub(crate) fn forward(second: bool, distance: u8) -> Self {
        let table = if second { &SECOND } else { &FIRST };
        table
            .get(usize::from(distance.min(3)))
            .copied()
            .unwrap_or(FIRST[0])
    }

    /// The scaling of a B field's backward vectors (clause 10.4.6.3). A second field's nearer
    /// backward reference is of the opposite parity, as a first field's forward one is.
    pub(crate) fn backward(second: bool, distance: u8) -> Self {
        let table = if second { &FIRST } else { &BACKWARD_FIRST };
        table
            .get(usize::from(distance.min(3)))
            .copied()
            .unwrap_or(FIRST[0])
    }
}

/// A motion vector predictor's candidates and result (figure 118).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Predicted {
    /// The predictor from the same field and from the opposite one.
    pub(crate) pair: [(i32, i32); 2],
    /// Candidates A and C as each field's predictor, where both lie in the picture and are
    /// inter: hybrid prediction may choose between them.
    pub(crate) hybrid: Option<[[(i32, i32); 2]; 2]>,
    /// Whether the dominant predictor is the opposite field's.
    pub(crate) dominant_opposite: bool,
}

impl Pic<'_> {
    /// Whether the field being decoded is the bottom one.
    #[inline]
    pub(crate) fn bottom(&self) -> bool {
        self.field.as_ref().is_some_and(|f| f.h.bottom)
    }

    /// The vector range in the picture's own units, vertically halved where vectors choose
    /// between two fields (clause 10.3.5.4.4.1).
    #[inline]
    pub(crate) fn field_range(&self, two: bool) -> (i32, i32) {
        let (x, y) = self.mv_range();
        (x, if two { y / 2 } else { y })
    }

    /// `m`, a vector into one field, as the predictor into the same field and into the
    /// opposite one (figures 119 and 127).
    fn both_fields(&self, m: Mv, s: &Scale) -> [(i32, i32); 2] {
        let own = (i32::from(m.x), i32::from(m.y));
        let (range_x, range_y) = self.field_range(true);
        // The other field's predictor is the same field's where the plain factor gives it.
        let to_same = m.opposite;
        let other = if to_same == s.plain_to_same {
            ((own.0 * s.plain) >> 8, (own.1 * s.plain) >> 8)
        } else {
            let one = |n: i32, limit: i32, zone: i32, offset: i32| {
                if n.abs() > limit {
                    n
                } else if n.abs() < zone {
                    (n * s.zoned.0) >> 8
                } else if n < 0 {
                    ((n * s.zoned.1) >> 8) - offset
                } else {
                    ((n * s.zoned.1) >> 8) + offset
                }
            };
            let x = one(own.0, 255, s.zone.0, s.offset.0).clamp(-range_x, range_x - 1);
            let y = one(own.1, 63, s.zone.1, s.offset.1);
            // An opposite field's vectors of a bottom field lie one higher.
            let up = i32::from(!to_same && self.bottom());
            (x, y.clamp(-range_y + up, range_y - 1 + up))
        };
        if to_same { [other, own] } else { [own, other] }
    }

    /// The predictors of luma block `blk`'s vector (or the macroblock's, where `whole`) from
    /// `grid` in a field with two references (figure 118).
    pub(crate) fn predict_two(
        &self,
        grid: &[Mv],
        at: (usize, usize),
        blk: usize,
        whole: bool,
        s: &Scale,
    ) -> Predicted {
        let [a, b, c] = self.candidates(grid, at, blk, whole);
        let narrow = self.mb_w == 1;
        let list: [Option<Mv>; 3] = match (a, c) {
            (None, _) => [c, None, None],
            (Some(_), None) if narrow => [a, None, None],
            _ => [a, b, c],
        };
        let alone = a.is_none() || (c.is_none() && narrow);
        let mut versions = [[(0, 0); 2]; 3];
        let (mut same, mut opposite, mut last) = (0, 0, None);
        for (i, m) in list.iter().enumerate() {
            let Some(m) = m.filter(|m| !m.intra) else {
                continue;
            };
            if let Some(v) = versions.get_mut(i) {
                *v = self.both_fields(m, s);
            }
            if m.opposite {
                opposite += 1;
            } else {
                same += 1;
            }
            last = Some(i);
        }
        let [va, vb, vc] = versions;
        let pick = |field: usize| -> (i32, i32) {
            let v = |n: [(i32, i32); 2]| n.get(field).copied().unwrap_or_default();
            if same + opposite > 1 && !alone {
                let (a, b, c) = (v(va), v(vb), v(vc));
                (median3(a.0, b.0, c.0), median3(a.1, b.1, c.1))
            } else {
                last.and_then(|i| versions.get(i)).map_or((0, 0), |n| v(*n))
            }
        };
        let inter = |m: Option<Mv>| m.is_some_and(|m| !m.intra);
        Predicted {
            pair: [pick(0), pick(1)],
            hybrid: (inter(a) && inter(c)).then_some([va, vc]),
            dominant_opposite: same <= opposite,
        }
    }

    /// The predictor of a vector in a field with one reference (figure 117), and candidates A
    /// and C where hybrid prediction may choose between them.
    pub(crate) fn predict_one(
        &self,
        grid: &[Mv],
        at: (usize, usize),
        blk: usize,
        whole: bool,
    ) -> (Vector, Option<[Vector; 2]>) {
        let [a, b, c] = self.candidates(grid, at, blk, whole);
        let v = |m: Mv| (i32::from(m.x), i32::from(m.y));
        let inter = |m: Option<Mv>| m.filter(|m| !m.intra).map(v);
        let (ia, ib, ic) = (inter(a), inter(b), inter(c));
        let median = |p: (i32, i32), q: (i32, i32), r: (i32, i32)| {
            (median3(p.0, q.0, r.0), median3(p.1, q.1, r.1))
        };
        let pred = if a.is_none() {
            ic.unwrap_or((0, 0))
        } else if c.is_none() && self.mb_w == 1 {
            ia.unwrap_or((0, 0))
        } else {
            match (ia, ib, ic) {
                (Some(p), Some(q), Some(r)) => median(p, q, r),
                (Some(p), Some(q), None) | (Some(p), None, Some(q)) | (None, Some(p), Some(q)) => {
                    median(p, q, (0, 0))
                }
                (Some(p), None, None) | (None, Some(p), None) | (None, None, Some(p)) => p,
                (None, None, None) => (0, 0),
            }
        };
        (pred, ia.zip(ic).map(|(a, c)| [a, c]))
    }

    /// Applies hybrid prediction (figure 120) to the predictor `pre`, with candidates A and C.
    pub(crate) fn field_hybrid(
        &mut self,
        pre: (i32, i32),
        ac: Option<[(i32, i32); 2]>,
    ) -> (i32, i32) {
        let Some([a, c]) = ac else {
            return pre;
        };
        let threshold = if self.halfpel() { 16 } else { 32 };
        let far = |m: (i32, i32)| (pre.0 - m.0).abs() + (pre.1 - m.1).abs() > threshold;
        if far(a) || far(c) {
            if self.bits.bit() { a } else { c }
        } else {
            pre
        }
    }

    /// The vector a differential and its predictor give (clause 10.3.5.4.4.1): into the
    /// `opposite` field or the same one, in a field with `two` references or one.
    pub(crate) fn field_vector(&self, d: &Diff, pred: (i32, i32), opposite: bool, two: bool) -> Mv {
        let (range_x, range_y) = self.field_range(two);
        let up = i32::from(opposite && self.bottom());
        Mv {
            x: smod(d.dx + pred.0, range_x) as i16,
            y: (smod(d.dy + pred.1 - up, range_y) + up) as i16,
            intra: false,
            opposite,
        }
    }

    /// The vector of block `blk` (or of the macroblock, where `whole`) whose differential is
    /// `d`, predicted from `grid` with `s`; `hybrid` is whether `HYBRIDPRED` may follow (P
    /// fields).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn field_mv(
        &mut self,
        grid_back: bool,
        at: (usize, usize),
        blk: usize,
        whole: bool,
        d: &Diff,
        s: &Scale,
        hybrid: bool,
    ) -> Mv {
        let two = self.field.as_ref().is_none_or(|f| f.h.two_references);
        let grid = if grid_back {
            &self.st.mv_back
        } else {
            &self.st.mv
        };
        if !two {
            let opposite = !self.field.as_ref().is_some_and(|f| f.h.second_reference);
            let (pre, ac) = self.predict_one(grid, at, blk, whole);
            let pred = if hybrid {
                self.field_hybrid(pre, ac)
            } else {
                pre
            };
            return self.field_vector(d, pred, opposite, false);
        }
        let p = self.predict_two(grid, at, blk, whole, s);
        let opposite = p.dominant_opposite != d.other;
        let field = usize::from(opposite);
        let of = |pair: [(i32, i32); 2]| pair.get(field).copied().unwrap_or_default();
        let pre = of(p.pair);
        let pred = if hybrid {
            self.field_hybrid(pre, p.hybrid.map(|[a, c]| [of(a), of(c)]))
        } else {
            pre
        };
        self.field_vector(d, pred, opposite, true)
    }
}
