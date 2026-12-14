//! Neighbouring locations in MBAFF frames (ITU-T H.264, 6.4.10 and 6.4.12.2), where macroblocks
//! come in pairs, each pair two frame macroblocks (top and bottom halves) or two field
//! macroblocks (top and bottom fields), and a macroblock's neighbours depend on both pairs'
//! kinds.
//!
//! The picture's grids hold a pair's top macroblock in the grid row above its bottom one,
//! whichever kind they are: grid index `g` names the macroblock at column `g % W` and grid row
//! `g / W`, its pair's row being half that.

use crate::picture::Current;

/// Where a location given relative to macroblock `g` lies (table 6-4): the macroblock holding
/// it, if it is there and decoded in slice `slice`, and the location in it. `(xn, yn)` is in
/// luma samples with `max` = (16, 16), or in chroma samples with (8, 8) for 4:2:0; locations
/// inside `g` are `g`'s own.
#[inline(never)]
pub(crate) fn locate(
    pic: &Current,
    g: usize,
    (xn, yn): (isize, isize),
    (max_w, max_h): (isize, isize),
    slice: u32,
) -> Option<(usize, isize, isize)> {
    let w = pic.mbs_x;
    let (gx, gy) = (g % w, g / w);
    let top = gy.is_multiple_of(2);
    let frame = !pic.mb(g).field;
    // The top macroblock of the pair `dx` pairs across and `dy` pair rows down from g's, if it
    // is decoded in the slice (6.4.10); its bottom macroblock is one grid row below.
    let pair = |dx: isize, dy: isize| -> Option<usize> {
        let x = usize::try_from(gx as isize + dx).ok().filter(|&x| x < w)?;
        let row = usize::try_from((gy / 2) as isize + dy).ok()?;
        let t = 2 * row * w + x;
        (pic.mbs.get(t)?.slice == slice).then_some(t)
    };
    let below = |t: usize| t + w;
    let field = |t: usize| pic.mb(t).field;
    let half = max_h / 2;
    let (n, y_m) = match (xn < 0, xn >= max_w, yn < 0) {
        (true, _, true) => match (frame, top) {
            (true, true) => (below(pair(-1, -1)?), yn),
            (true, false) => {
                let a = pair(-1, 0)?;
                if field(a) {
                    (below(a), (yn + max_h) >> 1)
                } else {
                    (a, yn)
                }
            }
            (false, true) => {
                let d = pair(-1, -1)?;
                if field(d) {
                    (d, yn)
                } else {
                    (below(d), 2 * yn)
                }
            }
            (false, false) => (below(pair(-1, -1)?), yn),
        },
        (true, _, false) if yn < max_h => {
            let a = pair(-1, 0)?;
            match (frame, top, field(a)) {
                (true, true, false) => (a, yn),
                (true, false, false) => (below(a), yn),
                (true, true, true) => (if yn % 2 == 0 { a } else { below(a) }, yn >> 1),
                (true, false, true) => {
                    let n = if yn % 2 == 0 { a } else { below(a) };
                    (n, (yn + max_h) >> 1)
                }
                (false, true, false) if yn < half => (a, yn << 1),
                (false, true, false) => (below(a), (yn << 1) - max_h),
                (false, false, false) if yn < half => (a, (yn << 1) + 1),
                (false, false, false) => (below(a), (yn << 1) + 1 - max_h),
                (false, true, true) => (a, yn),
                (false, false, true) => (below(a), yn),
            }
        }
        (false, false, true) => match (frame, top) {
            (true, true) => (below(pair(0, -1)?), yn),
            (true, false) => (g - w, yn),
            (false, true) => {
                let b = pair(0, -1)?;
                if field(b) {
                    (b, yn)
                } else {
                    (below(b), 2 * yn)
                }
            }
            (false, false) => (below(pair(0, -1)?), yn),
        },
        (false, false, false) if yn < max_h => (g, yn),
        (false, true, true) => match (frame, top) {
            (true, true) => (below(pair(1, -1)?), yn),
            (true, false) => return None,
            (false, true) => {
                let c = pair(1, -1)?;
                if field(c) {
                    (c, yn)
                } else {
                    (below(c), 2 * yn)
                }
            }
            (false, false) => (below(pair(1, -1)?), yn),
        },
        _ => return None,
    };
    Some((n, (xn + max_w) % max_w, (y_m + max_h) % max_h))
}

#[cfg(test)]
mod tests;
