//! Where a macroblock's edges are filtered for motion alone (8.7.2.1's bS 1).

use super::{Block, at, differ};
use crate::picture::{Current, MbInfo, Split};

/// What the motion grids hold of a macroblock: its 4x4 blocks' vectors by row, and its 8x8
/// blocks' pictures by row. Nothing asks for a macroblock outside the grids; one would read
/// as still and referring to nothing.
pub(super) struct Held {
    mv: [[[[i16; 2]; 2]; 4]; 4],
    pics: [[[i32; 2]; 2]; 2],
}

impl Held {
    /// The macroblock whose first 4x4 block is at (`x`, `y`) of the grid.
    #[inline]
    pub(super) fn of(pic: &Current, (x, y): (usize, usize)) -> Self {
        let (w4, w8) = (pic.w4(), pic.mbs_x * 2);
        let m = &pic.motion;
        Self {
            mv: std::array::from_fn(|r| row(&m.mv, (y + r) * w4 + x).unwrap_or_default()),
            pics: std::array::from_fn(|r| {
                row(&m.pics, (y / 2 + r) * w8 + x / 2).unwrap_or([[-1; 2]; 2])
            }),
        }
    }

    /// 4x4 block (`bx`, `by`) of the macroblock.
    #[inline]
    fn block(&self, bx: usize, by: usize) -> Block {
        let mv = self.mv.get(by).and_then(|r| r.get(bx));
        let pics = self.pics.get(by / 2).and_then(|r| r.get(bx / 2));
        (
            mv.copied().unwrap_or_default(),
            pics.copied().unwrap_or([-1; 2]),
        )
    }

    /// Whether the macroblock has one vector per list and one picture per list throughout
    /// ([`uniform`]).
    #[inline]
    pub(super) fn uniform(&self) -> bool {
        let (first, pics) = self.block(0, 0);
        self.mv.iter().flatten().all(|v| *v == first)
            && self.pics.iter().flatten().all(|v| *v == pics)
    }
}

impl Held {
    /// The four 4x4 blocks left of the macroblock's first column, top to bottom, read from the
    /// grids: the last column of the macroblock to the left.
    #[inline]
    fn left(pic: &Current, (x, y): (usize, usize)) -> [Block; 4] {
        let (w4, w8) = (pic.w4(), pic.mbs_x * 2);
        let m = &pic.motion;
        let px = x.wrapping_sub(1);
        std::array::from_fn(|r| {
            let mv = m.mv.get(((y + r) * w4).wrapping_add(px));
            let pics = m.pics.get((y / 2 + r / 2) * w8 + px / 2);
            (
                mv.copied().unwrap_or_default(),
                pics.copied().unwrap_or([-1; 2]),
            )
        })
    }

    /// The four 4x4 blocks above the macroblock's first row, left to right, read from the
    /// grids: the last row of the macroblock above, row `py` of the grid.
    #[inline]
    fn above(pic: &Current, (x, py): (usize, usize)) -> [Block; 4] {
        let (w4, w8) = (pic.w4(), pic.mbs_x * 2);
        let m = &pic.motion;
        let mv: [[[i16; 2]; 2]; 4] =
            row(&m.mv, py.wrapping_mul(w4).wrapping_add(x)).unwrap_or_default();
        let pics: [[i32; 2]; 2] = row(&m.pics, (py / 2) * w8 + x / 2).unwrap_or([[-1; 2]; 2]);
        std::array::from_fn(|c| {
            let pics = pics.get(c / 2).copied().unwrap_or([-1; 2]);
            (mv.get(c).copied().unwrap_or_default(), pics)
        })
    }
}

/// The `N` values of `grid` from `at` on.
#[inline]
pub(super) fn row<T: Copy, const N: usize>(grid: &[T], at: usize) -> Option<[T; N]> {
    grid.get(at..)?.first_chunk::<N>().copied()
}

/// Where the inter macroblock `q`, whose first 4x4 block is at `origin` of the grid, filters
/// for motion with bS 1 (8.7.2.1): a bit per 4x4 block, bit `4 * y + x`, set where its motion
/// differs from that of the block before it, to its left (vertical edges, the first mask) and
/// above it (horizontal ones, the second). Only blocks in `ask` are looked at; those of the
/// first column and the first row are compared with the macroblock across that edge.
/// `outer` holds the macroblocks across those edges, where they are asked about; the one
/// above has its last row of blocks at row `py` of the grid.
pub(super) fn moved(
    pic: &Current,
    q: &MbInfo,
    (x, y, py): (usize, usize, usize),
    outer: [Option<&MbInfo>; 2],
    ask: [u16; 2],
) -> [u16; 2] {
    match q.split {
        Split::Whole => return moved_whole(pic, q.field, (x, y, py), outer, ask),
        Split::Eights => return moved_eights(pic, q.field, (x, y, py), outer, ask),
        Split::Fours => {}
    }
    let held = Held::of(pic, (x, y));
    let mut out = [0u16; 2];
    // The first column and row against the macroblock across that edge, read once.
    if ask[0] & 0x1111 != 0 {
        for (r, before) in Held::left(pic, (x, y)).into_iter().enumerate() {
            let asked = (ask[0] >> (4 * r)) & 1 != 0;
            out[0] |= u16::from(asked && differ(before, held.block(0, r), q.field)) << (4 * r);
        }
    }
    if ask[1] & 0x000F != 0 {
        for (c, before) in Held::above(pic, (x, py)).into_iter().enumerate() {
            let asked = (ask[1] >> c) & 1 != 0;
            out[1] |= u16::from(asked && differ(before, held.block(c, 0), q.field)) << c;
        }
    }
    // Inside a macroblock of one motion nothing differs.
    if held.uniform() {
        return out;
    }
    for (dir, (out, ask)) in out
        .iter_mut()
        .zip([ask[0] & 0xEEEE, ask[1] & 0xFFF0])
        .enumerate()
    {
        let mut left = ask;
        while left != 0 {
            let bit = left.trailing_zeros() as usize;
            left &= left - 1;
            let (bx, by) = (bit % 4, bit / 4);
            let before = if dir == 0 {
                held.block(bx.wrapping_sub(1), by)
            } else {
                held.block(bx, by.wrapping_sub(1))
            };
            *out |= u16::from(differ(before, held.block(bx, by), q.field)) << bit;
        }
    }
    out
}

/// 4x4 block (`x`, `y`) of the grid, as the filter compares it.
#[inline(always)]
pub(super) fn block(pic: &Current, (x, y): (usize, usize)) -> Block {
    let (i, i8) = at(pic, (x, y));
    let m = &pic.motion;
    (
        m.mv.get(i).copied().unwrap_or_default(),
        m.pics.get(i8).copied().unwrap_or([-1; 2]),
    )
}

/// [`moved`] for a macroblock of one motion: nothing differs inside it, and beside another such
/// macroblock one comparison answers for the whole edge.
pub(super) fn moved_whole(
    pic: &Current,
    field: bool,
    (x, y, py): (usize, usize, usize),
    outer: [Option<&MbInfo>; 2],
    ask: [u16; 2],
) -> [u16; 2] {
    let own = block(pic, (x, y));
    let [left, top] = outer.map(|p| p.is_some_and(|p| p.split == Split::Whole));
    let ask = [ask[0] & 0x1111, ask[1] & 0x000F];
    // `asked` if the block at the place differs from the macroblock's.
    let side = |place: (usize, usize), asked: u16| {
        if asked != 0 && differ(block(pic, place), own, field) {
            asked
        } else {
            0
        }
    };
    let px = x.wrapping_sub(1);
    let mut out = [0u16; 2];
    if left {
        out[0] = side((px, y), ask[0]);
    } else if ask[0] != 0 {
        out[0] = (0..4).fold(0, |out, r| {
            out | side((px, y + r), ask[0] & (0x0001 << (4 * r)))
        });
    }
    if top {
        out[1] = side((x, py), ask[1]);
    } else if ask[1] != 0 {
        out[1] = (0..4).fold(0, |out, c| out | side((x + c, py), ask[1] & (1 << c)));
    }
    out
}

/// [`moved`] for a macroblock whose 8x8 blocks have one motion each: the edges between them are
/// looked at alone, and one comparison answers for the two quarters of a block's side, but
/// beside a macroblock that may be split finer.
pub(super) fn moved_eights(
    pic: &Current,
    field: bool,
    (x, y, py): (usize, usize, usize),
    outer: [Option<&MbInfo>; 2],
    ask: [u16; 2],
) -> [u16; 2] {
    let [b0, b1, b2, b3] =
        [(x, y), (x + 2, y), (x, y + 2), (x + 2, y + 2)].map(|place| block(pic, place));
    // `asked` if the two blocks differ.
    let between = |p: Block, q: Block, asked: u16| {
        if asked != 0 && differ(p, q, field) {
            asked
        } else {
            0
        }
    };
    let [v, h] = ask;
    let mut out = [
        between(b0, b1, v & 0x0044) | between(b2, b3, v & 0x4400),
        between(b0, b2, h & 0x0300) | between(b1, b3, h & 0x0C00),
    ];
    let [left, top] = outer.map(|p| p.is_some_and(|p| p.split == Split::Fours));
    let px = x.wrapping_sub(1);
    if v & 0x1111 != 0 {
        let across = |r: usize, q: Block, bits: u16| between(block(pic, (px, y + r)), q, v & bits);
        out[0] |= if left {
            across(0, b0, 0x0001)
                | across(1, b0, 0x0010)
                | across(2, b2, 0x0100)
                | across(3, b2, 0x1000)
        } else {
            across(0, b0, 0x0011) | across(2, b2, 0x1100)
        };
    }
    if h & 0x000F != 0 {
        let across = |c: usize, q: Block, bits: u16| between(block(pic, (x + c, py)), q, h & bits);
        out[1] |= if top {
            across(0, b0, 0x0001)
                | across(1, b0, 0x0002)
                | across(2, b1, 0x0004)
                | across(3, b1, 0x0008)
        } else {
            across(0, b0, 0x0003) | across(2, b1, 0x000C)
        };
    }
    out
}
