//! Motion vector prediction (ITU-T H.264, 8.4.1.3): the neighbouring partitions' vectors and
//! reference indices (8.4.1.3.2), the median and the directional rules of 16x8 and 8x16
//! partitions, and P_Skip's vector (8.4.1.1).

use crate::layer::Here;
use crate::picture::{Current, Layout, within};
use crate::tables::BLOCK_INDEX;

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

/// What an intra neighbour gives, or one that doesn't use the list.
const NONE: Neighbour = (-1, [0, 0]);

/// The motion an intra neighbour gives: in one list, or in both.
trait Intra {
    const INTRA: Self;
}

impl Intra for Neighbour {
    const INTRA: Self = NONE;
}

impl Intra for ([i8; 2], [[i16; 2]; 2]) {
    const INTRA: Self = ([-1; 2], [[0; 2]; 2]);
}

/// The motion in list `list` of 4x4 block (`x`, `y`) of the grid, of an inter macroblock, as the
/// grids hold it.
#[inline(always)]
fn held(pic: &Current, list: usize, (x, y): (usize, usize)) -> Neighbour {
    let refs = pic.motion.refs.get((y / 2) * pic.mbs_x * 2 + x / 2);
    let r = refs.and_then(|r| r.get(list)).copied().unwrap_or(-1);
    if r < 0 {
        return NONE;
    }
    let mv = pic.motion.mv.get(y * pic.w4() + x);
    let mv = mv.and_then(|m| m.get(list)).copied().unwrap_or_default();
    (r, mv.map(i32::from))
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
        return Some(NONE);
    }
    let (r, mv) = held(pic, list, (x, y));
    if !L::PAIRS || n == mb || r < 0 {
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
    let found = if L::PAIRS {
        abc_in_pairs::<L>(pic, (mb, slice), list, p)
    } else {
        in_raster(pic, (mb, slice), p, |block| held(pic, list, block))
    };
    debug_assert_eq!(
        found,
        {
            let (x, y, w) = (p.x as isize, p.y as isize, p.w as isize);
            let at = (mb, slice, p.before);
            [
                neighbour::<L>(pic, at, list, x - 1, y),
                neighbour::<L>(pic, at, list, x, y - 1),
                neighbour::<L>(pic, at, list, x + w, y - 1)
                    .or_else(|| corner::<L>(pic, at, list, x, y)),
            ]
        },
        "the neighbours of the partition at {p:?}"
    );
    found
}

/// [`abc`] in both lists.
pub(crate) fn abc_of_both<L: Layout>(
    pic: &Current,
    at: (usize, u32),
    p: Part,
) -> [[Option<Neighbour>; 3]; 2] {
    let each = || [0, 1].map(|list| abc::<L>(pic, at, list, p));
    if L::PAIRS {
        return each();
    }
    let found = in_raster(pic, at, p, |(x, y)| {
        let refs = pic.motion.refs.get((y / 2) * pic.mbs_x * 2 + x / 2);
        let mv = pic.motion.mv.get(y * pic.w4() + x);
        (
            refs.copied().unwrap_or([-1; 2]),
            mv.copied().unwrap_or_default(),
        )
    });
    let [first, second] = [0, 1].map(|list: usize| {
        found.map(|n| {
            n.map(|(refs, mv)| match refs.get(list) {
                Some(&r) if r >= 0 => (r, mv.get(list).map_or([0; 2], |v| v.map(i32::from))),
                _ => NONE,
            })
        })
    });
    debug_assert_eq!([first, second], each(), "each list by itself");
    [first, second]
}

/// [`abc`] in raster order. The partition's place in its macroblock says which macroblock each
/// neighbour is in: its own, where A, B and D come before it and C does by its index, or the one
/// to the left, above, above and right, or above and left, which is there if it was decoded in
/// the same slice. `held` gives an inter block's motion.
#[inline(always)]
fn in_raster<N: Copy + Intra>(
    pic: &Current,
    (mb, slice): (usize, u32),
    p: Part,
    held: impl Fn((usize, usize)) -> N,
) -> [Option<N>; 3] {
    let (x, y, w) = (p.x, p.y, p.w);
    let (left, top, right) = (x % 4 == 0, y % 4 == 0, x % 4 + w == 4);
    let own = |x: usize, y: usize| Some(held((x, y)));
    let of = |n: Option<usize>, x: usize, y: usize| {
        let m = pic.mbs.get(n?).filter(|m| m.slice == slice)?;
        Some(if m.kind.intra() {
            N::INTRA
        } else {
            held((x, y))
        })
    };
    let above = mb.checked_sub(pic.mbs_x);
    let (px, py) = (x.wrapping_sub(1), y.wrapping_sub(1));
    let a = if !left {
        own(px, y)
    } else {
        of((x != 0).then(|| mb.wrapping_sub(1)), px, y)
    };
    let b = if !top { own(x, py) } else { of(above, x, py) };
    let c = match (top, right) {
        (true, false) => of(above, x + w, py),
        (true, true) if x + w == pic.w4() => None,
        (true, true) => of(above.map(|n| n + 1), x + w, py),
        // Right of the macroblock nothing is decoded yet.
        (false, true) => None,
        (false, false) => {
            let index = BLOCK_INDEX.get((py % 4) * 4 + x % 4 + w);
            index
                .is_some_and(|&index| index < p.before)
                .then(|| held((x + w, py)))
        }
    };
    let c = c.or_else(|| match (left, top) {
        (false, false) => own(px, py),
        (false, true) => of(above, px, py),
        (true, false) => of((x != 0).then(|| mb.wrapping_sub(1)), px, py),
        (true, true) => of(above.filter(|_| x != 0).map(|n| n.wrapping_sub(1)), px, py),
    });
    [a, b, c]
}

/// [`abc`] in an MBAFF frame.
fn abc_in_pairs<L: Layout>(
    pic: &Current,
    (mb, slice): (usize, u32),
    list: usize,
    p: Part,
) -> [Option<Neighbour>; 3] {
    let (x, y, w) = (p.x as isize, p.y as isize, p.w as isize);
    let at = (mb, slice, p.before);
    // A neighbour in the partition's own macroblock is there if it comes before the
    // partition; only one in another macroblock is searched for.
    let first = (p.x & !3, p.y & !3);
    let inside = |nx: isize, ny: isize| {
        let own = within(first, nx, ny, p.before);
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
    let a = if p.x.is_multiple_of(4) {
        outside(pic.left_block::<L>(here, p.y % 4))
    } else {
        beside(x - 1, y)
    };
    let b = if p.y.is_multiple_of(4) {
        outside(pic.above_block::<L>(here, p.x % 4))
    } else {
        beside(x, y - 1)
    };
    let d = || inside(x - 1, y - 1).unwrap_or_else(|| corner::<L>(pic, at, list, x, y));
    let c = beside(x + w, y - 1).or_else(d);
    [a, b, c]
}

/// The median of three.
fn median(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

/// `mvpLX` (8.4.1.3) of a partition referring to `ref_idx`, from its neighbours `n`.
pub(crate) fn predict(n: [Option<Neighbour>; 3], ref_idx: i8, rule: Rule) -> [i32; 2] {
    let [a, b, c] = n;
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
        _ => (a.unwrap_or(NONE), b.unwrap_or(NONE), c.unwrap_or(NONE)),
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
