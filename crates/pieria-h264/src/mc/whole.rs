//! A whole macroblock predicted at whole-sample vectors from inside its references, with the
//! default weights: the commonest prediction of a quiet picture, a skipped macroblock's above
//! all. Its samples are the references' own, or the mean of two, so they go from the
//! references' planes to the picture's with nothing between: no room for predictions, no
//! filter, no weights.

use super::chroma_vector;
use super::interp::{Src, Whole};
use crate::picture::{Current, held};
use crate::sample::Kept;
use crate::simd;
use crate::slice::{RefPic, Slice, parity};
use crate::store::View;

/// The three planes' samples a list's prediction of the macroblock at (`x`, `y`) is, where it
/// is the reference's own: a whole-sample vector `mv`, luma and chroma, into a picture held
/// whole whose samples all lie inside it. The rows it reads are waited for.
fn sources<'a, S: Kept>(
    s: &Slice<'_>,
    rp: &RefPic<'a>,
    (x, y): (usize, usize),
    mv: [i16; 2],
) -> Option<[Src<'a, S>; 3]> {
    let mv = mv.map(i32::from);
    let mvc = chroma_vector(mv, parity(s.structure), rp);
    if mv[0] & 3 != 0 || mv[1] & 3 != 0 || mvc[0] & 7 != 0 || mvc[1] & 7 != 0 {
        return None;
    }
    let view = rp.frame.view(rp.structure);
    let View::Whole(frame) = view else {
        return None;
    };
    // As for any block: the rows the 6-tap filter would reach below it.
    let bottom = (y + 16 + 2) as isize + (mv[1] >> 2) as isize;
    view.wait_line(usize::try_from(bottom).unwrap_or(0));
    let [py, pcb, pcr] = frame.whole_planes::<S>()?;
    let size = view.size();
    let half = (size.0 / 2, size.1 / 2);
    let from = (
        x as isize + (mv[0] >> 2) as isize,
        y as isize + (mv[1] >> 2) as isize,
    );
    let chroma_from = (
        (x / 2) as isize + (mvc[0] >> 3) as isize,
        (y / 2) as isize + (mvc[1] >> 3) as isize,
    );
    let plane = |data, width| Whole {
        data,
        first: 0,
        stride: width,
    };
    Some([
        plane(py, size.0).inside(size, from, (16, 16))?,
        plane(pcb, half.0).inside(half, chroma_from, (8, 8))?,
        plane(pcr, half.0).inside(half, chroma_from, (8, 8))?,
    ])
}

/// Predicts the macroblock whose first 4x4 block is (`ox`, `oy`) of the grid, of one motion,
/// by copying where it can: from one reference, or as the mean of two. Says whether it did;
/// where it didn't, nothing of the prediction is written that the usual way doesn't write
/// again. Not for MBAFF frames, whose macroblocks may be fields.
pub(super) fn copied<S: Kept>(s: &Slice<'_>, pic: &mut Current, (ox, oy): (usize, usize)) -> bool {
    if pic.mbaff || s.mb_parity.is_some() {
        return false;
    }
    let (w4, w8) = (pic.w4(), pic.mbs_x * 2);
    let refs = pic.motion.refs.get((oy / 2) * w8 + ox / 2).copied();
    let mvs = pic.motion.mv.get(oy * w4 + ox).copied();
    let (Some(refs), Some([mv0, mv1])) = (refs, mvs) else {
        return false;
    };
    // Whole samples of luma and of chroma, whose vectors are in eighths.
    if [mv0, mv1].iter().flatten().any(|v| v & 7 != 0) {
        return false;
    }
    // The default weights, or weights that come to them.
    if s.settled.of(refs.map(|r| r.max(-1))) != Some([None; 3]) {
        return false;
    }
    let of = |list: usize, r: i8, mv| {
        let rp = s.refs.get(list)?.get(usize::try_from(r).ok()?)?;
        sources::<S>(s, rp, (4 * ox, 4 * oy), mv)
    };
    let from = match refs {
        [r0, r1] if r0 >= 0 && r1 >= 0 => (of(0, r0, mv0), of(1, r1, mv1)),
        [r0, r1] if r1 < 0 => (of(0, r0, mv0), None),
        [_, r1] => (of(1, r1, mv1), None),
    };
    let two = refs.iter().all(|&r| r >= 0);
    let width = pic.planes.width;
    let luma = held(4 * oy * width + 4 * ox, pic.planes.base(width, 16));
    let chroma = held(2 * oy * (width / 2) + 2 * ox, pic.planes.base(width / 2, 8));
    let [y, cb, cr] = S::planes_mut(&mut pic.planes);
    match from {
        (Some([a, b, c]), None) if !two => {
            simd::copy_of::<S, 16>(y, luma, width, a)
                && simd::copy_of::<S, 8>(cb, chroma, width / 2, b)
                && simd::copy_of::<S, 8>(cr, chroma, width / 2, c)
        }
        (Some([a0, b0, c0]), Some([a1, b1, c1])) => {
            simd::mean_of::<S, 16>(y, luma, width, (a0, a1))
                && simd::mean_of::<S, 8>(cb, chroma, width / 2, (b0, b1))
                && simd::mean_of::<S, 8>(cr, chroma, width / 2, (c0, c1))
        }
        _ => false,
    }
}
