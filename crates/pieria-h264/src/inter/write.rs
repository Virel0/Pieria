//! A block's vectors, their differences and its reference indices written to the picture's
//! grids.

use crate::picture::Current;

/// Writes `value` to the `h` rows of `w` (4, 2 or 1) places of `grid`, whose rows are `width`
/// long, from place (`x`, `y`) on, a row at a time.
#[inline(always)]
pub(super) fn write<T: Copy>(
    grid: &mut [T],
    width: usize,
    (x, y, w, h): (usize, usize, usize, usize),
    value: T,
) {
    match w {
        4 => write_rows::<T, 4>(grid, width, (x, y, h), value),
        2 => write_rows::<T, 2>(grid, width, (x, y, h), value),
        _ => write_rows::<T, 1>(grid, width, (x, y, h), value),
    }
}

/// [`write`] of rows of `W`.
#[inline(always)]
pub(super) fn write_rows<T: Copy, const W: usize>(
    grid: &mut [T],
    width: usize,
    (x, y, h): (usize, usize, usize),
    value: T,
) {
    debug_assert!(x.is_multiple_of(W) && width.is_multiple_of(W));
    let (places, _) = grid.as_chunks_mut::<W>();
    for row in y..y + h {
        if let Some(places) = places.get_mut((row * width + x) / W) {
            *places = [value; W];
        }
    }
}

/// Writes reference index `r` of list `list` to the 8x8 blocks the 4x4 area (x, y, w, h) of
/// the grid covers.
pub(super) fn write_ref(
    pic: &mut Current,
    list: usize,
    (x, y, w, h): (usize, usize, usize, usize),
    r: i8,
) {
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
/// area (x, y, w, h) of the grid, which has one motion. The first list's are read before the
/// second's, and written with zeros for the second list: nothing is left to write for an area
/// that doesn't use it.
pub(super) fn write_mv(
    pic: &mut Current,
    list: usize,
    area: (usize, usize, usize, usize),
    mv: [i32; 2],
    mvd: [i32; 2],
) {
    let mv = mv.map(|v| v.clamp(-32768, 32767) as i16);
    let mvd = mvd.map(|v| v.unsigned_abs().min(255) as u8);
    if list == 0 {
        return write_both(pic, area, [mv, [0; 2]], [mvd, [0; 2]]);
    }
    let at = area.1 * pic.w4() + area.0;
    let first = |v: Option<&[[i16; 2]; 2]>| v.map_or([0; 2], |&[first, _]| first);
    let mv = [first(pic.motion.mv.get(at)), mv];
    let mvd = [pic.mvd.get(at).map_or([0; 2], |&[first, _]| first), mvd];
    write_both(pic, area, mv, mvd);
}

/// Writes both lists' vectors `mv`, and the magnitudes of their differences `mvd`, to the 4x4
/// area (x, y, w, h) of the grid.
pub(super) fn write_both(
    pic: &mut Current,
    area: (usize, usize, usize, usize),
    mv: [[i16; 2]; 2],
    mvd: [[u8; 2]; 2],
) {
    let w4 = pic.w4();
    write(&mut pic.motion.mv, w4, area, mv);
    write(&mut pic.mvd, w4, area, mvd);
}

/// Writes the vectors `mv` of both lists, with no differences, to the 4x4 area `area` of the
/// grid: a directly predicted block's.
pub(super) fn write_direct(
    pic: &mut Current,
    area: (usize, usize, usize, usize),
    mv: [[i32; 2]; 2],
) {
    let mv = mv.map(|v| v.map(|c| c.clamp(-32768, 32767) as i16));
    write_both(pic, area, mv, [[0; 2]; 2]);
}
