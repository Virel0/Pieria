//! The deblocking filter (ITU-T H.264, 8.7), run over a whole picture once its slices are
//! decoded: macroblock by macroblock in address order, each one's vertical edges left to right,
//! then its horizontal edges top to bottom, luma and both chroma components.

use crate::picture::{Current, Kind, MbInfo};
use crate::tables::chroma_qp;

/// α′ by `indexA` (table 8-16).
const ALPHA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 17, 20,
    22, 25, 28, 32, 36, 40, 45, 50, 56, 63, 71, 80, 90, 101, 113, 127, 144, 162, 182, 203, 226,
    255, 255,
];

/// β′ by `indexB` (table 8-16).
const BETA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 6, 6, 7, 7, 8, 8,
    9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
];

/// tC0′ by `indexA` from 17 and bS from 1 to 3 (table 8-17); 0 below 17.
const TC0: [[u8; 3]; 35] = [
    [0, 0, 1],
    [0, 0, 1],
    [0, 0, 1],
    [0, 0, 1],
    [0, 1, 1],
    [0, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 2],
    [1, 1, 2],
    [1, 1, 2],
    [1, 1, 2],
    [1, 2, 3],
    [1, 2, 3],
    [2, 2, 3],
    [2, 2, 4],
    [2, 3, 4],
    [2, 3, 4],
    [3, 3, 5],
    [3, 4, 6],
    [3, 4, 6],
    [4, 5, 7],
    [4, 5, 8],
    [4, 6, 9],
    [5, 7, 10],
    [6, 8, 11],
    [6, 8, 13],
    [7, 10, 14],
    [8, 11, 16],
    [9, 12, 18],
    [10, 13, 20],
    [11, 15, 23],
    [13, 17, 25],
];

/// One edge's filtering: its strength per 4 luma samples, and the thresholds.
#[derive(Debug, Clone, Copy)]
struct Edge {
    bs: [u8; 4],
    alpha: i32,
    beta: i32,
    /// tC0 per 4 luma samples.
    tc0: [i32; 4],
}

impl Edge {
    fn new(bs: [u8; 4], qp_av: i32, (offset_a, offset_b): (i8, i8)) -> Self {
        let index_a = (qp_av + i32::from(offset_a)).clamp(0, 51) as usize;
        let index_b = (qp_av + i32::from(offset_b)).clamp(0, 51) as usize;
        let tc0 = bs.map(|b| {
            let row = index_a.checked_sub(17).and_then(|i| TC0.get(i));
            match (row, b) {
                (Some(row), 1..=3) => i32::from(row.get(usize::from(b) - 1).copied().unwrap_or(0)),
                _ => 0,
            }
        });
        Self {
            bs,
            alpha: i32::from(ALPHA.get(index_a).copied().unwrap_or(0)),
            beta: i32::from(BETA.get(index_b).copied().unwrap_or(0)),
            tc0,
        }
    }
}

/// Filters the samples across an edge at `q0`, the first sample past it, with `step` between
/// samples across it (8.7.2.3 and 8.7.2.4).
fn line(plane: &mut [u8], q0: usize, step: usize, bs: u8, e: &Edge, tc0: i32, chroma: bool) {
    let at = |k: isize| q0.checked_add_signed(k * step as isize);
    let get = |plane: &[u8], k: isize| at(k).and_then(|i| plane.get(i)).map(|&v| i32::from(v));
    // Most lines aren't filtered: the four samples nearest the edge tell.
    let (Some(p1), Some(p0), Some(q0), Some(q1)) =
        (get(plane, -2), get(plane, -1), get(plane, 0), get(plane, 1))
    else {
        return;
    };
    if (p0 - q0).abs() >= e.alpha || (p1 - p0).abs() >= e.beta || (q1 - q0).abs() >= e.beta {
        return;
    }
    // p3, p2, p1, p0, q0, q1, q2, q3, as far as they're there.
    let mut v = [None; 8];
    for (k, slot) in (-4..4).zip(v.iter_mut()) {
        *slot = get(plane, k);
    }
    if let Some(out) = filtered(v, bs, e, tc0, chroma) {
        for (k, value) in (-4..4).zip(out) {
            if let (Some(value), Some(s)) = (value, at(k).and_then(|i| plane.get_mut(i))) {
                *s = value.clamp(0, 255) as u8;
            }
        }
    }
}

/// The filtered samples of a line across an edge, `v` being p3 to q3: None where the line
/// isn't filtered, else each sample's new value or None to keep it.
fn filtered(
    v: [Option<i32>; 8],
    bs: u8,
    e: &Edge,
    tc0: i32,
    chroma: bool,
) -> Option<[Option<i32>; 8]> {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v;
    let (p1, p0, q0, q1) = (p1?, p0?, q0?, q1?);
    if (p0 - q0).abs() >= e.alpha || (p1 - p0).abs() >= e.beta || (q1 - q0).abs() >= e.beta {
        return None;
    }
    let mut out = [None; 8];
    if chroma {
        if bs == 4 {
            out[3] = Some((2 * p1 + p0 + q1 + 2) >> 2);
            out[4] = Some((2 * q1 + q0 + p1 + 2) >> 2);
        } else {
            let tc = tc0 + 1;
            let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
            out[3] = Some(p0 + delta);
            out[4] = Some(q0 - delta);
        }
        return Some(out);
    }
    let (p2, q2) = (p2?, q2?);
    let ap = (p2 - p0).abs();
    let aq = (q2 - q0).abs();
    if bs == 4 {
        let strong = (p0 - q0).abs() < (e.alpha >> 2) + 2;
        let (p3, q3) = (p3.unwrap_or(p2), q3.unwrap_or(q2));
        if ap < e.beta && strong {
            out[3] = Some((p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3);
            out[2] = Some((p2 + p1 + p0 + q0 + 2) >> 2);
            out[1] = Some((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3);
        } else {
            out[3] = Some((2 * p1 + p0 + q1 + 2) >> 2);
        }
        if aq < e.beta && strong {
            out[4] = Some((p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3);
            out[5] = Some((p0 + q0 + q1 + q2 + 2) >> 2);
            out[6] = Some((2 * q3 + 3 * q2 + q1 + q0 + p0 + 4) >> 3);
        } else {
            out[4] = Some((2 * q1 + q0 + p1 + 2) >> 2);
        }
        return Some(out);
    }
    let tc = tc0 + i32::from(ap < e.beta) + i32::from(aq < e.beta);
    let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
    out[3] = Some(p0 + delta);
    out[4] = Some(q0 - delta);
    if ap < e.beta {
        out[2] = Some(p1 + ((p2 + ((p0 + q0 + 1) >> 1) - (p1 << 1)) >> 1).clamp(-tc0, tc0));
    }
    if aq < e.beta {
        out[5] = Some(q1 + ((q2 + ((p0 + q0 + 1) >> 1) - (q1 << 1)) >> 1).clamp(-tc0, tc0));
    }
    Some(out)
}

/// A macroblock's `QPY` as the filter takes it: 0 for I_PCM (8.7.2.2).
fn qp(m: &MbInfo) -> i32 {
    if m.kind == Kind::Pcm {
        0
    } else {
        i32::from(m.qp)
    }
}

/// Whether the 4x4 blocks at grid indices `p` and `q` (4x4 blocks `bp` and `bq` of their
/// macroblocks, raster) predict differently enough to filter with bS 1 (8.7.2.1).
fn moves(pic: &Current, (p, q): (usize, usize), (p8, q8): (usize, usize)) -> bool {
    let m = &pic.motion;
    let (Some(mp), Some(mq)) = (m.mv.get(p), m.mv.get(q)) else {
        return false;
    };
    let ids = |i: usize| m.pics.get(i).copied().unwrap_or([-1, -1]);
    let (ip, iq) = (ids(p8), ids(q8));
    let count = |ids: [i32; 2]| ids.iter().filter(|&&i| i >= 0).count();
    if count(ip) != count(iq) {
        return true;
    }
    let far = |a: [i16; 2], b: [i16; 2]| {
        (i32::from(a[0]) - i32::from(b[0])).abs() >= 4
            || (i32::from(a[1]) - i32::from(b[1])).abs() >= 4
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
/// `mp` and `bq` of `mq`, at grid indices `p` and `q` (8.7.2.1).
fn strength(
    pic: &Current,
    (mp, mq): (usize, usize),
    (bp, bq): (usize, usize),
    mb_edge: bool,
) -> u8 {
    let (a, b) = (pic.mb(mp), pic.mb(mq));
    if a.kind.intra() || b.kind.intra() {
        return if mb_edge { 4 } else { 3 };
    }
    if a.nonzero & (1 << bp) != 0 || b.nonzero & (1 << bq) != 0 {
        return 2;
    }
    let w4 = pic.w4();
    let grid = |mb: usize, blk: usize| {
        let x = (mb % pic.mbs_x) * 4 + blk % 4;
        let y = (mb / pic.mbs_x) * 4 + blk / 4;
        (y * w4 + x, (y / 2) * pic.mbs_x * 2 + x / 2)
    };
    let (p, p8) = grid(mp, bp);
    let (q, q8) = grid(mq, bq);
    u8::from(moves(pic, (p, q), (p8, q8)))
}

/// Filters one edge of macroblock `mb`: vertical at 4x4 column `k` (0 to 3) or horizontal at
/// row `k`, against macroblock `other` (`mb` itself inside it).
fn edge(pic: &mut Current, mb: usize, other: usize, vertical: bool, k: usize) {
    let q = pic.mb(mb);
    let p = pic.mb(other);
    let mut bs = [0u8; 4];
    for (i, b) in bs.iter_mut().enumerate() {
        let (bq, bp) = if vertical {
            (4 * i + k, if k == 0 { 4 * i + 3 } else { 4 * i + k - 1 })
        } else {
            (4 * k + i, if k == 0 { 12 + i } else { 4 * (k - 1) + i })
        };
        *b = strength(pic, (other, mb), (bp, bq), k == 0);
    }
    if bs == [0; 4] {
        return;
    }
    let offsets = (q.filter.1, q.filter.2);
    let width = pic.planes.width;
    let (mx, my) = ((mb % pic.mbs_x) * 16, (mb / pic.mbs_x) * 16);
    let e = Edge::new(bs, (qp(&p) + qp(&q) + 1) >> 1, offsets);
    for i in 0..16 {
        let (x, y) = if vertical {
            (mx + 4 * k, my + i)
        } else {
            (mx + i, my + 4 * k)
        };
        let step = if vertical { 1 } else { width };
        let b = e.bs.get(i / 4).copied().unwrap_or(0);
        if b > 0 {
            line(
                &mut pic.planes.y,
                y * width + x,
                step,
                b,
                &e,
                e.tc0.get(i / 4).copied().unwrap_or(0),
                false,
            );
        }
    }
    if k % 2 == 1 {
        return;
    }
    let cw = width / 2;
    for comp in 0..2 {
        let offset = |m: &MbInfo| i32::from(m.chroma_offsets.get(comp).copied().unwrap_or(0));
        let qpc = |m: &MbInfo| i32::from(chroma_qp(qp(m), offset(m)));
        let e = Edge::new(bs, (qpc(&p) + qpc(&q) + 1) >> 1, offsets);
        let plane = if comp == 0 {
            &mut pic.planes.cb
        } else {
            &mut pic.planes.cr
        };
        for i in 0..8 {
            let (x, y) = if vertical {
                (mx / 2 + 2 * k, my / 2 + i)
            } else {
                (mx / 2 + i, my / 2 + 2 * k)
            };
            let step = if vertical { 1 } else { cw };
            let b = e.bs.get(i / 2).copied().unwrap_or(0);
            if b > 0 {
                line(
                    plane,
                    y * cw + x,
                    step,
                    b,
                    &e,
                    e.tc0.get(i / 2).copied().unwrap_or(0),
                    true,
                );
            }
        }
    }
}

/// Runs the deblocking filter over the picture.
pub(crate) fn picture(pic: &mut Current) {
    for mb in 0..pic.mbs.len() {
        let m = pic.mb(mb);
        if m.kind == Kind::None || m.filter.0 == 1 {
            continue;
        }
        let across = |pic: &Current, n: Option<usize>| {
            n.filter(|&n| m.filter.0 != 2 || pic.mb(n).slice == m.slice)
                .filter(|&n| pic.mb(n).kind != Kind::None)
        };
        let left = across(pic, (mb % pic.mbs_x != 0).then(|| mb - 1));
        let top = across(pic, mb.checked_sub(pic.mbs_x));
        let inner: &[usize] = if m.transform_8x8 { &[2] } else { &[1, 2, 3] };
        if let Some(n) = left {
            edge(pic, mb, n, true, 0);
        }
        for &k in inner {
            edge(pic, mb, mb, true, k);
        }
        if let Some(n) = top {
            edge(pic, mb, n, false, 0);
        }
        for &k in inner {
            edge(pic, mb, mb, false, k);
        }
    }
}
