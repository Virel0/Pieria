//! The boundary filtering strength bS of each edge of a macroblock (ITU-T H.264, 8.7.2.1),
//! worked out once per edge before any sample is filtered.

use crate::picture::{Current, MbInfo, Split};

/// The motion of a 4x4 block as the filter compares it: its vector of each list, and the
/// pictures its 8x8 block refers to.
type Block = ([[i16; 2]; 2], [i32; 2]);

/// Whether the 4x4 blocks at grid indices `p` and `q` (4x4 blocks `bp` and `bq` of their
/// macroblocks, raster) predict differently enough to filter with bS 1 (8.7.2.1): [`differ`]
/// on what the grids hold of them.
fn moves(pic: &Current, (p, q): (usize, usize), (p8, q8): (usize, usize), field: bool) -> bool {
    let m = &pic.motion;
    let (Some(mp), Some(mq)) = (m.mv.get(p), m.mv.get(q)) else {
        return false;
    };
    let ids = |i: usize| m.pics.get(i).copied().unwrap_or([-1, -1]);
    differ((*mp, ids(p8)), (*mq, ids(q8)), field)
}

/// Whether two 4x4 blocks predict differently enough to filter the edge between them with bS
/// 1 (8.7.2.1). Vectors differ enough at 4 quarter frame samples: 2 vertically between field
/// macroblocks, whose vectors count field lines (`field`).
#[inline]
fn differ((mp, ip): Block, (mq, iq): Block, field: bool) -> bool {
    // The same pictures and vectors, as most neighbours have: nothing below differs.
    if ip == iq && mp == mq {
        return false;
    }
    differ_apart((mp, ip), (mq, iq), field)
}

/// [`differ`] for blocks whose pictures or vectors aren't all the same.
fn differ_apart((mp, ip): Block, (mq, iq): Block, field: bool) -> bool {
    let count = |ids: [i32; 2]| ids.iter().filter(|&&i| i >= 0).count();
    if count(ip) != count(iq) {
        return true;
    }
    let limit_y = if field { 2 } else { 4 };
    let far = |a: [i16; 2], b: [i16; 2]| {
        (i32::from(a[0]) - i32::from(b[0])).abs() >= 4
            || (i32::from(a[1]) - i32::from(b[1])).abs() >= limit_y
    };
    if count(ip) == 1 {
        let lp = usize::from(ip[0] < 0);
        let lq = usize::from(iq[0] < 0);
        let (Some(&rp), Some(&rq), Some(&vp), Some(&vq)) =
            (ip.get(lp), iq.get(lq), mp.get(lp), mq.get(lq))
        else {
            return true;
        };
        return rp != rq || far(vp, vq);
    }
    let [p0, p1] = ip;
    let [q0, q1] = iq;
    let ([vp0, vp1], [vq0, vq1]) = (mp, mq);
    if !((p0 == q0 && p1 == q1) || (p0 == q1 && p1 == q0)) {
        return true;
    }
    if p0 != p1 {
        if p0 == q0 {
            far(vp0, vq0) || far(vp1, vq1)
        } else {
            far(vp0, vq1) || far(vp1, vq0)
        }
    } else {
        (far(vp0, vq0) || far(vp1, vq1)) && (far(vp0, vq1) || far(vp1, vq0))
    }
}

/// The strength of the edge between the 4x4 blocks at raster positions `bp` of macroblock
/// `mp`, `a`, and `bq` of `mq`, `b`, neither intra (8.7.2.1).
pub(super) fn strength(
    pic: &Current,
    (mp, mq): (usize, usize),
    (a, b): (&MbInfo, &MbInfo),
    (bp, bq): (usize, usize),
) -> u8 {
    if a.nonzero & (1 << bp) != 0 || b.nonzero & (1 << bq) != 0 {
        return 2;
    }
    let grid = |mb: usize, blk: usize| {
        let (x, y) = origin(pic, mb);
        at(pic, (x + blk % 4, y + blk / 4))
    };
    let (p, p8) = grid(mp, bp);
    let (q, q8) = grid(mq, bq);
    u8::from(moves(pic, (p, q), (p8, q8), b.field))
}

/// Where macroblock `mb`'s first 4x4 block is in the picture's grid: its column and row.
pub(super) fn origin(pic: &Current, mb: usize) -> (usize, usize) {
    pic.first_block(mb)
}

/// The places of 4x4 block (`x`, `y`) of the grid in the motion's grids: by 4x4 block (vectors)
/// and by 8x8 block (pictures).
fn at(pic: &Current, (x, y): (usize, usize)) -> (usize, usize) {
    (y * pic.w4() + x, (y / 2) * pic.mbs_x * 2 + x / 2)
}

/// The strengths of one edge of macroblock `q`, whose first 4x4 block is at `origin` of the
/// grid ([`origin`]), by quarter: vertical at 4x4 column `k` (0 to 3) or horizontal at row `k`,
/// against macroblock `p`, the one left of it or above it in the grid for `k` 0 and `q` itself
/// inside it. `uniform` says `q` has one motion throughout ([`uniform`]).
pub(super) fn strengths(
    pic: &Current,
    (q, origin): (&MbInfo, (usize, usize)),
    p: &MbInfo,
    (vertical, k): (bool, usize),
    uniform: bool,
) -> [u8; 4] {
    if p.kind.intra() || q.kind.intra() {
        // bS 4 at macroblock edges, but horizontal ones of field macroblocks (field pictures'
        // among them), which take 3.
        let four = k == 0 && (vertical || !(p.field || q.field));
        return [if four { 4 } else { 3 }; 4];
    }
    if k != 0 && uniform {
        // One vector and reference for the whole macroblock: inside it, only coefficients
        // count.
        return std::array::from_fn(|i| {
            let (bq, bp) = if vertical {
                (4 * i + k, 4 * i + k - 1)
            } else {
                (4 * k + i, 4 * (k - 1) + i)
            };
            2 * (((q.nonzero >> bq) | (q.nonzero >> bp)) & 1) as u8
        });
    }
    let (x0, y0) = origin;
    let mut bs = [0u8; 4];
    for (i, b) in bs.iter_mut().enumerate() {
        // The block across the edge is the one before in the grid, in `p` where `k` is 0.
        let (bq, bp, xq, yq) = if vertical {
            (4 * i + k, 4 * i + (k + 3) % 4, x0 + k, y0 + i)
        } else {
            (4 * k + i, 4 * ((k + 3) % 4) + i, x0 + i, y0 + k)
        };
        if p.nonzero & (1 << bp) != 0 || q.nonzero & (1 << bq) != 0 {
            *b = 2;
            continue;
        }
        let (xp, yp) = if vertical {
            (xq.wrapping_sub(1), yq)
        } else {
            (xq, yq.wrapping_sub(1))
        };
        let (pi, p8) = at(pic, (xp, yp));
        let (qi, q8) = at(pic, (xq, yq));
        *b = u8::from(moves(pic, (pi, qi), (p8, q8), q.field));
    }
    bs
}

/// Whether the macroblock whose first 4x4 block is at (`x`, `y`) of the grid ([`origin`]) has
/// one vector per list and one picture per list throughout, so none of its inner edges
/// filters for motion.
pub(super) fn uniform(pic: &Current, (x, y): (usize, usize)) -> bool {
    let w4 = pic.w4();
    let w8 = pic.mbs_x * 2;
    let first = pic.motion.mv.get(y * w4 + x);
    let rows = (0..4).all(|r| {
        let at = (y + r) * w4 + x;
        pic.motion
            .mv
            .get(at..at + 4)
            .is_some_and(|row| row.iter().all(|v| Some(v) == first))
    });
    let at = (y / 2) * w8 + x / 2;
    let pics = pic.motion.pics.get(at);
    rows && (0..2).all(|r| {
        let at = (y / 2 + r) * w8 + x / 2;
        pic.motion
            .pics
            .get(at..at + 2)
            .is_some_and(|row| row.iter().all(|v| Some(v) == pics))
    })
}

/// What the motion grids hold of a macroblock: its 4x4 blocks' vectors by row, and its 8x8
/// blocks' pictures by row. Nothing asks for a macroblock outside the grids; one would read
/// as still and referring to nothing.
struct Held {
    mv: [[[[i16; 2]; 2]; 4]; 4],
    pics: [[[i32; 2]; 2]; 2],
}

impl Held {
    /// The macroblock whose first 4x4 block is at (`x`, `y`) of the grid.
    #[inline]
    fn of(pic: &Current, (x, y): (usize, usize)) -> Self {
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
    fn uniform(&self) -> bool {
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
    /// grids: the last row of the macroblock above.
    #[inline]
    fn above(pic: &Current, (x, y): (usize, usize)) -> [Block; 4] {
        let (w4, w8) = (pic.w4(), pic.mbs_x * 2);
        let m = &pic.motion;
        let py = y.wrapping_sub(1);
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
fn row<T: Copy, const N: usize>(grid: &[T], at: usize) -> Option<[T; N]> {
    grid.get(at..)?.first_chunk::<N>().copied()
}

/// The strengths of a macroblock edge between an intra macroblock and `p`, or `q` and an
/// intra one: 4, but 3 on the horizontal edges of field macroblocks (field pictures' among
/// them).
fn intra_outer(p: &MbInfo, q: &MbInfo, vertical: bool) -> [u8; 4] {
    [if vertical || !(p.field || q.field) {
        4
    } else {
        3
    }; 4]
}

/// Bits `k`, `4 + k`, `8 + k` and `12 + k` of `mask`, as bits 0 to 3: column `k` of a mask of
/// 4x4 blocks, bit `4 * y + x`, by row.
#[inline]
fn column(mask: u16, k: usize) -> u16 {
    // Each of the four bits, 4 apart, is moved to its place among bits 12 to 15 by one term of
    // the product; the other terms land on bits of their own, outside those.
    let spaced = u32::from(mask >> k) & 0x1111;
    ((spaced * 0x1248) >> 12) as u16 & 0xF
}

/// One edge's strengths by quarter from bit `i` of `coded` (bS 2) and of `moved` (bS 1) for
/// quarter `i`.
#[inline]
fn quarters(coded: u16, moved: u16) -> [u8; 4] {
    // Bits 0 to 3 to the lowest bit of a byte each: each byte takes its bit from one term of the
    // product, which has bit `i` at `8 i` by the term `7 i` places up.
    let spread = |bits: u16| (u32::from(bits & 0xF) * 0x0020_4081) & 0x0101_0101;
    (spread(coded) << 1 | spread(moved & !coded)).to_le_bytes()
}

/// Where the inter macroblock `q`, whose first 4x4 block is at `origin` of the grid, filters
/// for motion with bS 1 (8.7.2.1): a bit per 4x4 block, bit `4 * y + x`, set where its motion
/// differs from that of the block before it, to its left (vertical edges, the first mask) and
/// above it (horizontal ones, the second). Only blocks in `ask` are looked at; those of the
/// first column and the first row are compared with the macroblock across that edge.
/// `outer` holds the macroblocks across those edges, where they are asked about.
fn moved(
    pic: &Current,
    q: &MbInfo,
    (x, y): (usize, usize),
    outer: [Option<&MbInfo>; 2],
    ask: [u16; 2],
) -> [u16; 2] {
    match q.split {
        Split::Whole => return moved_whole(pic, q.field, (x, y), outer, ask),
        Split::Eights => return moved_eights(pic, q.field, (x, y), outer, ask),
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
        for (c, before) in Held::above(pic, (x, y)).into_iter().enumerate() {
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
fn block(pic: &Current, (x, y): (usize, usize)) -> Block {
    let (i, i8) = at(pic, (x, y));
    let m = &pic.motion;
    (
        m.mv.get(i).copied().unwrap_or_default(),
        m.pics.get(i8).copied().unwrap_or([-1; 2]),
    )
}

/// [`moved`] for a macroblock of one motion: nothing differs inside it, and beside another such
/// macroblock one comparison answers for the whole edge.
fn moved_whole(
    pic: &Current,
    field: bool,
    (x, y): (usize, usize),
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
    let (px, py) = (x.wrapping_sub(1), y.wrapping_sub(1));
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
fn moved_eights(
    pic: &Current,
    field: bool,
    (x, y): (usize, usize),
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
    let (px, py) = (x.wrapping_sub(1), y.wrapping_sub(1));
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

/// The strengths of every edge of macroblock `q` of a picture that isn't an MBAFF frame,
/// whose first 4x4 block is at `origin` of the grid: vertical edges then horizontal ones, each
/// by quarter, as [`strengths`] gives them one edge at a time. `outer` holds the macroblocks
/// across its left and its top edge, where those edges are filtered; the inner edges an 8x8
/// transform has no samples to filter at stay 0.
// Always inlined, as `coeff_token` of `cavlc.rs` is and for the same reason.
#[inline(always)]
pub(super) fn macroblock(
    pic: &Current,
    (q, origin): (&MbInfo, (usize, usize)),
    outer: [Option<&MbInfo>; 2],
) -> [[[u8; 4]; 4]; 2] {
    let inner: &[usize] = if q.transform_8x8 { &[2] } else { &[1, 2, 3] };
    let mut bs = [[[0u8; 4]; 4]; 2];
    if q.kind.intra() {
        for (dir, (edges, p)) in bs.iter_mut().zip(outer).enumerate() {
            if let Some(p) = p {
                edges[0] = intra_outer(p, q, dir == 0);
            }
            for &k in inner {
                if let Some(e) = edges.get_mut(k) {
                    *e = [3; 4];
                }
            }
        }
        return bs;
    }
    // The blocks on each direction's edges that are filtered: the inner edges' (but those an
    // 8x8 transform leaves out), and the first column's and row's where the macroblock across
    // is there and not intra, which decides its edge by itself.
    let own: [u16; 2] = if q.transform_8x8 {
        [0x4444, 0x0F00]
    } else {
        [0xEEEE, 0xFFF0]
    };
    let [left, top] = outer;
    let first = |p: Option<&MbInfo>, blocks: u16| {
        if p.is_some_and(|p| !p.kind.intra()) {
            blocks
        } else {
            0
        }
    };
    let edges = [own[0] | first(left, 0x1111), own[1] | first(top, 0x000F)];
    // bS 2 where the block or the one before it across the edge holds coefficients: the one
    // before is the bit below (left) or four below (above), and for the first column or row
    // the neighbour's last.
    let nz = q.nonzero;
    let before = [
        left.map_or(0, |p| (p.nonzero >> 3) & 0x1111),
        top.map_or(0, |p| p.nonzero >> 12),
    ];
    let coded = [
        (nz | ((nz << 1) & 0xEEEE) | before[0]) & edges[0],
        (nz | (nz << 4) | before[1]) & edges[1],
    ];
    let ask = [edges[0] & !coded[0], edges[1] & !coded[1]];
    let moved = if ask == [0; 2] {
        ask
    } else {
        moved(pic, q, origin, outer, ask)
    };
    // Most macroblocks of quiet pictures have neither: their edges stay 0.
    if coded != [0; 2] || moved != [0; 2] {
        let [vertical, horizontal] = &mut bs;
        for (k, (v, h)) in vertical.iter_mut().zip(horizontal).enumerate() {
            *v = quarters(column(coded[0], k), column(moved[0], k));
            *h = quarters((coded[1] >> (4 * k)) & 0xF, (moved[1] >> (4 * k)) & 0xF);
        }
    }
    for (dir, (edges, p)) in bs.iter_mut().zip(outer).enumerate() {
        if let Some(p) = p.filter(|p| p.kind.intra()) {
            edges[0] = intra_outer(p, q, dir == 0);
        }
    }
    bs
}

#[cfg(test)]
mod tests;
