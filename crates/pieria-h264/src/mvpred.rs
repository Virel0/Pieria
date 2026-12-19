//! Motion vector prediction (ITU-T H.264, 8.4.1.3): the neighbouring partitions' vectors and
//! reference indices (8.4.1.3.2), the median and the directional rules of 16x8 and 8x16
//! partitions, and P_Skip's vector (8.4.1.1).

use crate::layer::Here;
use crate::picture::{Current, Layout, within};

/// A neighbouring partition's reference index and vector in one list: −1 and a zero vector
/// where it is intra or doesn't use the list.
pub(crate) type Neighbour = (i8, [i32; 2]);

/// Which rule beyond the median a partition's prediction follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    Median,
    /// The top 16x8 partition: B first.
    Top,
    /// The bottom 16x8 partition: A first.
    Bottom,
    /// The left 8x16 partition: A first.
    Left,
    /// The right 8x16 partition: C first.
    Right,
}

/// A partition being predicted: its top-left 4x4 block in the picture's grid, its width in
/// 4x4 blocks, and the `luma4x4BlkIdx` of its first block in its macroblock.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Part {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) before: u8,
}

/// The neighbour of macroblock `mb` at 4x4 block (`x`, `y`) of the grid in list `list`, if
/// there is one: decoded in slice `slice`, and in `mb` only if before block `before`. In an
/// MBAFF frame, a frame neighbour of a field macroblock or the other way round has its vertical
/// vector and reference index scaled to the current macroblock's (8-217 to 8-220).
pub(crate) fn neighbour<L: Layout>(
    pic: &Current,
    (mb, slice, before): (usize, u32, u8),
    list: usize,
    x: isize,
    y: isize,
) -> Option<Neighbour> {
    motion_of::<L>(pic, mb, list, pic.block_at::<L>(x, y, mb, before, slice)?)
}

/// The neighbour D of the partition whose top-left 4x4 block is (`x`, `y`): the block above
/// and left of it, as [`neighbour`] gives it.
fn corner<L: Layout>(
    pic: &Current,
    (mb, slice, before): (usize, u32, u8),
    list: usize,
    x: isize,
    y: isize,
) -> Option<Neighbour> {
    motion_of::<L>(
        pic,
        mb,
        list,
        pic.corner::<L>(x - 1, y - 1, mb, before, slice)?,
    )
}

/// The motion in list `list` of 4x4 block (`x`, `y`) of the grid, in macroblock `n`, as
/// macroblock `mb` sees it.
fn motion_of<L: Layout>(
    pic: &Current,
    mb: usize,
    list: usize,
    (n, x, y): (usize, usize, usize),
) -> Option<Neighbour> {
    if n != mb && pic.mb(n).kind.intra() {
        return Some((-1, [0, 0]));
    }
    let r = pic
        .motion
        .refs
        .get((y / 2) * pic.mbs_x * 2 + x / 2)
        .and_then(|r| r.get(list))
        .copied()
        .unwrap_or(-1);
    if r < 0 {
        return Some((-1, [0, 0]));
    }
    let mv = pic
        .motion
        .mv
        .get(y * pic.w4() + x)
        .and_then(|m| m.get(list))
        .map_or([0, 0], |m| [i32::from(m[0]), i32::from(m[1])]);
    if !L::PAIRS || n == mb {
        return Some((r, mv));
    }
    Some(match (pic.mb(mb).field, pic.mb(n).field) {
        (true, false) => (r.saturating_mul(2), [mv[0], mv[1] / 2]),
        (false, true) => (r / 2, [mv[0], mv[1] * 2]),
        _ => (r, mv),
    })
}

/// The neighbours A, B and C of a partition (C replaced by D where it isn't there), each None
/// where it isn't there.
pub(crate) fn abc<L: Layout>(
    pic: &Current,
    (mb, slice): (usize, u32),
    list: usize,
    p: Part,
) -> [Option<Neighbour>; 3] {
    let (x, y, w) = (p.x as isize, p.y as isize, p.w as isize);
    let at = (mb, slice, p.before);
    // A neighbour in the partition's own macroblock is there if it comes before the
    // partition; only one in another macroblock is searched for. (In an MBAFF frame, where a
    // search is a call; in raster order the search is as short.)
    let first = (p.x & !3, p.y & !3);
    let inside = |nx: isize, ny: isize| {
        let own = within(first, nx, ny, p.before).filter(|_| L::PAIRS);
        own.map(|decoded| {
            decoded
                .then(|| motion_of::<L>(pic, mb, list, (mb, nx as usize, ny as usize)))
                .flatten()
        })
    };
    let beside = |nx, ny| inside(nx, ny).unwrap_or_else(|| neighbour::<L>(pic, at, list, nx, ny));
    // In an MBAFF frame, a neighbour left of the macroblock or above it is found from the
    // macroblock's side, as the contexts find it.
    let here = Here {
        mb,
        slice,
        intra: false,
        first,
    };
    let outside = |found: Option<(usize, usize, usize)>| {
        found.and_then(|block| motion_of::<L>(pic, mb, list, block))
    };
    let a = if L::PAIRS && p.x.is_multiple_of(4) {
        outside(pic.left_block::<L>(here, p.y % 4))
    } else {
        beside(x - 1, y)
    };
    let b = if L::PAIRS && p.y.is_multiple_of(4) {
        outside(pic.above_block::<L>(here, p.x % 4))
    } else {
        beside(x, y - 1)
    };
    let d = || inside(x - 1, y - 1).unwrap_or_else(|| corner::<L>(pic, at, list, x, y));
    let c = beside(x + w, y - 1).or_else(d);
    debug_assert_eq!(
        [a, b, c],
        [
            neighbour::<L>(pic, at, list, x - 1, y),
            neighbour::<L>(pic, at, list, x, y - 1),
            neighbour::<L>(pic, at, list, x + w, y - 1)
                .or_else(|| corner::<L>(pic, at, list, x, y)),
        ],
        "the neighbours of the partition at ({x}, {y})"
    );
    [a, b, c]
}

/// The median of three.
fn median(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

/// `mvpLX` (8.4.1.3) of a partition referring to `ref_idx`, from its neighbours `n`.
pub(crate) fn predict(n: [Option<Neighbour>; 3], ref_idx: i8, rule: Rule) -> [i32; 2] {
    let [a, b, c] = n;
    let unavailable = (-1, [0, 0]);
    let directional = match rule {
        Rule::Top => b,
        Rule::Bottom | Rule::Left => a,
        Rule::Right => c,
        Rule::Median => None,
    };
    if let Some((r, mv)) = directional
        && r == ref_idx
    {
        return mv;
    }
    let (a, b, c) = match (a, b, c) {
        (Some(a), None, None) => (a, a, a),
        _ => (
            a.unwrap_or(unavailable),
            b.unwrap_or(unavailable),
            c.unwrap_or(unavailable),
        ),
    };
    let matches = [a, b, c].iter().filter(|n| n.0 == ref_idx).count();
    if matches == 1 {
        for (r, mv) in [a, b, c] {
            if r == ref_idx {
                return mv;
            }
        }
    }
    [
        median(a.1[0], b.1[0], c.1[0]),
        median(a.1[1], b.1[1], c.1[1]),
    ]
}

/// P_Skip's vector (8.4.1.1) for macroblock `mb` whose top-left 4x4 block is (`x`, `y`).
pub(crate) fn p_skip<L: Layout>(
    pic: &Current,
    (mb, slice): (usize, u32),
    x: usize,
    y: usize,
) -> [i32; 2] {
    let p = Part {
        x,
        y,
        w: 4,
        before: 0,
    };
    let n = abc::<L>(pic, (mb, slice), 0, p);
    let [a, b, _] = n;
    match (a, b) {
        (None, _) | (_, None) => [0, 0],
        (Some((0, [0, 0])), _) | (_, Some((0, [0, 0]))) => [0, 0],
        _ => predict(n, 0, Rule::Median),
    }
}

#[cfg(test)]
mod tests;
