//! The boundary filtering strength bS of each edge of a macroblock (ITU-T H.264, 8.7.2.1),
//! worked out once per edge before any sample is filtered.

use crate::picture::{Current, MbInfo};

/// Whether the 4x4 blocks at grid indices `p` and `q` (4x4 blocks `bp` and `bq` of their
/// macroblocks, raster) predict differently enough to filter with bS 1 (8.7.2.1). Vectors
/// differ enough at 4 quarter frame samples: 2 vertically between field macroblocks, whose
/// vectors count field lines (`field`).
fn moves(pic: &Current, (p, q): (usize, usize), (p8, q8): (usize, usize), field: bool) -> bool {
    let m = &pic.motion;
    let (Some(mp), Some(mq)) = (m.mv.get(p), m.mv.get(q)) else {
        return false;
    };
    let ids = |i: usize| m.pics.get(i).copied().unwrap_or([-1, -1]);
    let (ip, iq) = (ids(p8), ids(q8));
    // The same pictures and vectors, as most neighbours have: nothing below differs.
    if ip == iq && mp == mq {
        return false;
    }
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
    let ([vp0, vp1], [vq0, vq1]) = (*mp, *mq);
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
    ((mb % pic.mbs_x) * 4, (mb / pic.mbs_x) * 4)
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
