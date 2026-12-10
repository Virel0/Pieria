//! Motion vectors (H.262 6.2.5.2 and 7.6.3): reading them, their predictors and the dual-prime
//! arithmetic.

use crate::bits::Bits;
use crate::block::Corrupt;
use crate::tables::Tables;

/// A macroblock's prediction type (Tables 6-17 and 6-18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Motion {
    /// Frame-based, in a frame picture.
    Frame,
    /// Field-based: in a frame picture, a vector for each field; in a field picture, one.
    Field,
    /// Dual-prime.
    Dual,
    /// 16 × 8 motion compensation, in a field picture.
    Half,
}

impl Motion {
    /// `motion_vector_count`, and whether `mv_format` is field.
    fn shape(self, frame_picture: bool) -> (usize, bool) {
        match (self, frame_picture) {
            (Self::Frame, _) => (1, false),
            (Self::Field, true) | (Self::Half, _) => (2, true),
            (Self::Field, false) | (Self::Dual, _) => (1, true),
        }
    }
}

/// A macroblock's motion vectors, `vector'[r][s][t]` in half luma samples, with r 2 and 3 the
/// dual-prime vectors derived for the opposite parity, and `motion_vertical_field_select[r][s]`
/// (true for the bottom field).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Vectors {
    pub(crate) v: [[[i32; 2]; 2]; 4],
    pub(crate) select: [[bool; 2]; 2],
}

/// The motion vector predictors, `PMV[r][s][t]`.
pub(crate) type Predictors = [[[i32; 2]; 2]; 2];

/// What [`read`] needs of the picture.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Picture {
    pub(crate) f_code: [[u8; 2]; 2],
    pub(crate) frame: bool,
}

/// Reads `motion_vectors(s)` for a macroblock of type `motion` (6.2.5.2), updating the
/// predictors as 7.6.3.1 does, and gives `dmvector` for dual-prime.
pub(crate) fn read(
    bits: &mut Bits<'_>,
    t: &Tables,
    pic: &Picture,
    motion: Motion,
    s: usize,
    pmv: &mut Predictors,
    out: &mut Vectors,
) -> Result<[i32; 2], Corrupt> {
    let (count, field) = motion.shape(pic.frame);
    let dual = motion == Motion::Dual;
    let mut dmv = [0; 2];
    for r in 0..count {
        if count == 2 || (field && !dual) {
            let select = bits.bit();
            if let Some(sel) = out.select.get_mut(r).and_then(|x| x.get_mut(s)) {
                *sel = select;
            }
        }
        for (tt, d) in dmv.iter_mut().enumerate() {
            let f_code = pic
                .f_code
                .get(s)
                .and_then(|f| f.get(tt))
                .copied()
                .unwrap_or(0);
            let halve = field && tt == 1 && pic.frame;
            let Some(p) = pmv
                .get_mut(r)
                .and_then(|x| x.get_mut(s))
                .and_then(|x| x.get_mut(tt))
            else {
                return Err(Corrupt);
            };
            let prediction = if halve { *p >> 1 } else { *p };
            let v = component(bits, t, f_code, prediction)?;
            *p = if halve { v * 2 } else { v };
            if let Some(o) = out
                .v
                .get_mut(r)
                .and_then(|x| x.get_mut(s))
                .and_then(|x| x.get_mut(tt))
            {
                *o = v;
            }
            if dual {
                *d = i32::from(t.dmvector.read(bits).ok_or(Corrupt)?);
            }
        }
    }
    if count == 1
        && let [first, second] = pmv
        && let (Some(a), Some(b)) = (first.get(s), second.get_mut(s))
    {
        *b = *a;
    }
    Ok(dmv)
}

/// One component of a vector from `motion_code` and `motion_residual` (7.6.3.1), added to its
/// prediction and wrapped into the range `f_code` gives.
fn component(bits: &mut Bits<'_>, t: &Tables, f_code: u8, prediction: i32) -> Result<i32, Corrupt> {
    if !(1..=9).contains(&f_code) {
        return Err(Corrupt);
    }
    let code = i32::from(t.motion.read(bits).ok_or(Corrupt)?);
    let r_size = u32::from(f_code - 1);
    let f = 1 << r_size;
    let delta = if f == 1 || code == 0 {
        code
    } else {
        let residual = bits.read(r_size) as i32;
        let d = (code.abs() - 1) * f + residual + 1;
        if code < 0 { -d } else { d }
    };
    let (high, low, range) = (16 * f - 1, -16 * f, 32 * f);
    let mut v = prediction + delta;
    if v < low {
        v += range;
    }
    if v > high {
        v -= range;
    }
    Ok(v)
}

/// `x // 2`: halves rounded away from zero.
fn half_away(x: i32) -> i32 {
    if x >= 0 {
        (x + 1) >> 1
    } else {
        -((1 - x) >> 1)
    }
}

/// The dual-prime vectors for the opposite parity (7.6.3.6), from the decoded field vector
/// `vector'[0][0]` and `dmvector`: `vector'[2][0]` and, in a frame picture, `vector'[3][0]`.
/// `top_field_first` matters only in a frame picture; in a field picture, `parity` is the
/// field's.
pub(crate) fn dual_prime(
    vec: &mut Vectors,
    dmv: [i32; 2],
    frame: bool,
    top_field_first: bool,
    parity: usize,
) {
    let v = vec.v[0][0];
    // m[parity_ref][parity_pred] (Table 7-11) and e (Table 7-12) for each derived vector.
    let derive = |m: i32, e: i32| {
        [
            half_away(v[0] * m) + dmv[0],
            half_away(v[1] * m) + e + dmv[1],
        ]
    };
    if frame {
        let (m10, m01) = if top_field_first { (1, 3) } else { (3, 1) };
        // The top field from the bottom reference field, the bottom from the top one.
        vec.v[2][0] = derive(m10, -1);
        vec.v[3][0] = derive(m01, 1);
    } else {
        let e = if parity == 0 { -1 } else { 1 };
        vec.v[2][0] = derive(1, e);
    }
}

#[cfg(test)]
mod tests;
