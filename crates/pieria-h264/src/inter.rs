//! An inter macroblock's motion (ITU-T H.264, 8.4.1), written to the picture's grids. This part
//! of the decoder has intra macroblocks only: they give their neighbours no motion. Inter
//! prediction comes with the next part, which takes P and B slices.

use crate::error::Corrupt;
use crate::layer::{Entropy, Here};
use crate::mbtype::MbType;
use crate::picture::Current;
use crate::slice::Slice;

/// The top-left 4x4 block of macroblock `mb` in the grid.
fn origin(pic: &Current, mb: usize) -> (usize, usize) {
    ((mb % pic.mbs_x) * 4, (mb / pic.mbs_x) * 4)
}

/// Writes reference index `r` of list `list` to the 8x8 blocks the 4x4 area (x, y, w, h) of
/// the grid covers.
fn write_ref(pic: &mut Current, list: usize, (x, y, w, h): (usize, usize, usize, usize), r: i8) {
    let w8 = pic.mbs_x * 2;
    for y8 in (y / 2)..(y + h).div_ceil(2) {
        for x8 in (x / 2)..(x + w).div_ceil(2) {
            if let Some(e) = pic
                .motion
                .refs
                .get_mut(y8 * w8 + x8)
                .and_then(|e| e.get_mut(list))
            {
                *e = r;
            }
        }
    }
}

/// Writes vector `mv` of list `list`, and the magnitudes of its difference `mvd`, to the 4x4
/// area (x, y, w, h) of the grid.
fn write_mv(
    pic: &mut Current,
    list: usize,
    (x, y, w, h): (usize, usize, usize, usize),
    mv: [i32; 2],
    mvd: [i32; 2],
) {
    let w4 = pic.w4();
    let mv = mv.map(|v| v.clamp(-32768, 32767) as i16);
    let mvd = mvd.map(|v| v.unsigned_abs().min(255) as u8);
    for yy in y..y + h {
        for xx in x..x + w {
            let i = yy * w4 + xx;
            if let Some(e) = pic.motion.mv.get_mut(i).and_then(|e| e.get_mut(list)) {
                *e = mv;
            }
            if let Some(e) = pic.mvd.get_mut(i).and_then(|e| e.get_mut(list)) {
                *e = mvd;
            }
        }
    }
}

/// Gives macroblock `mb` no motion: an intra macroblock's, as its neighbours see it.
pub(crate) fn no_motion(pic: &mut Current, mb: usize) {
    let (x, y) = origin(pic, mb);
    for list in 0..2 {
        write_ref(pic, list, (x, y, 4, 4), -1);
        write_mv(pic, list, (x, y, 4, 4), [0, 0], [0, 0]);
    }
    set_pics(None, pic, mb);
}

/// Records the pictures the references of macroblock `mb` name, for the deblocking filter and
/// later pictures' direct prediction; with no slice, none.
fn set_pics(s: Option<&Slice<'_>>, pic: &mut Current, mb: usize) {
    let (x, y) = origin(pic, mb);
    let w8 = pic.mbs_x * 2;
    for b8 in 0..4 {
        let i = (y / 2 + b8 / 2) * w8 + x / 2 + b8 % 2;
        let refs = pic.motion.refs.get(i).copied().unwrap_or([-1, -1]);
        let mut ids = [-1; 2];
        for (list, id) in ids.iter_mut().enumerate() {
            let r = refs.get(list).copied().unwrap_or(-1);
            if let Some(p) = s.and_then(|s| s.reference(list, r)) {
                *id = p.frame.id;
            }
        }
        if let Some(e) = pic.motion.pics.get_mut(i) {
            *e = ids;
        }
    }
}

/// The motion of an inter macroblock: refused, as P and B slices are refused before any
/// macroblock of theirs is read.
pub(crate) fn prediction<E: Entropy>(
    _: &mut E,
    _: &Slice<'_>,
    _: &mut Current,
    _: Here,
    _: MbType,
) -> Result<bool, Corrupt> {
    Err(Corrupt)
}

/// The motion of a skipped macroblock, which only P and B slices have.
pub(crate) fn skipped(_: &Slice<'_>, _: &mut Current, _: usize) {}

/// The inter prediction of a macroblock, which only P and B slices have.
pub(crate) fn predict(_: &Slice<'_>, _: &mut Current, _: usize) {}
