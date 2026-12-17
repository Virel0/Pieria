//! The deblocking filter of MBAFF frames (ITU-T H.264, 8.7 with `MbaffFrameFlag` 1): pair by
//! pair in address order, each field macroblock filtered on its own lines (every other line of
//! its pair), and the edges between a frame macroblock and a field pair taken line by line:
//! across a left edge each line meets the macroblock of the other pair holding the sample to
//! its left, and the top edge of a frame pair under a field pair is filtered twice, once for
//! each field (8.7.1). Such mixed edges filter with bS 1 at least (8.7.2.1).

use super::filter::{self, LUMA_LINES};
use super::{chroma, chroma_qp_av, edge, luma, qp, strength, thresholds};
use crate::picture::{Current, Kind, MbInfo, held};

/// Runs the deblocking filter over grid rows `range` of an MBAFF frame, two to a pair row, in
/// address order; the pair rows above must have been filtered already.
pub(super) fn rows(pic: &mut Current, range: std::ops::Range<usize>) {
    let w = pic.mbs_x;
    for pair_row in range.start / 2..range.end.div_ceil(2) {
        for x in 0..w {
            for half in 0..2 {
                macroblock(pic, (2 * pair_row + half) * w + x);
            }
        }
    }
}

/// The macroblock holding luma sample (`x`, `y`) of the frame, and the sample's line in it.
fn mb_at(pic: &Current, x: usize, y: usize) -> (usize, usize) {
    let w = pic.mbs_x;
    let (line, top) = (y % 32, 2 * (y / 32) * w + x / 16);
    if pic.mb(top).field {
        (top + (line % 2) * w, line / 2)
    } else {
        (top + (line / 16) * w, line % 16)
    }
}

/// Whether 4x4 block (`bx`, `by`) of macroblock `n` holds coefficients.
fn coded(m: &MbInfo, bx: usize, by: usize) -> bool {
    m.nonzero & (1 << (4 * by + bx)) != 0
}

/// bS of the macroblock edge between block (`bp` raster) of macroblock `pn` and block `bq` of
/// macroblock `g` (8.7.2.1), `vertical` or not.
fn edge_bs(
    pic: &Current,
    (pn, p): (usize, &MbInfo),
    (g, q): (usize, &MbInfo),
    (bp, bq): (usize, usize),
    vertical: bool,
) -> u8 {
    let mixed = p.field != q.field;
    if p.kind.intra() || q.kind.intra() {
        return if vertical || !(p.field || q.field) {
            4
        } else {
            3
        };
    }
    if mixed {
        let c = |m: &MbInfo, b: usize| coded(m, b % 4, b / 4);
        return if c(p, bp) || c(q, bq) { 2 } else { 1 };
    }
    strength::strength(pic, (pn, g), (p, q), (bp, bq))
}

/// The thresholds of one line: α, β, and the line's bS and tC0.
fn line_params(bs: u8, qp_av: i32, offsets: (i8, i8)) -> ((i16, i16), (i16, i16)) {
    let t = thresholds::<LUMA_LINES>([bs; 4], qp_av, offsets);
    let (b, c) = (t.bs.first().copied(), t.tc0.first().copied());
    ((b.unwrap_or(0), c.unwrap_or(0)), (t.alpha, t.beta))
}

/// Filters macroblock `g`: its left edge line by line, its inner vertical edges, its top edge
/// (twice in field mode for a frame macroblock under a field pair), then its inner horizontal
/// edges, each luma then chroma. Luma and chroma are apart, so each sees the order of 8.7.
fn macroblock(pic: &mut Current, g: usize) {
    let m = pic.mb(g);
    if m.kind == Kind::None || m.filter.0 == 1 {
        return;
    }
    let w = pic.mbs_x;
    let open = |pic: &Current, n: usize| {
        let o = pic.mb(n);
        o.kind != Kind::None && (m.filter.0 != 2 || o.slice == m.slice)
    };
    if !g.is_multiple_of(w) {
        left_edge(pic, g, &m, &open);
    }
    inner(pic, g, &m, true);
    let row = g / w;
    let bottom = row % 2 == 1;
    if row >= 2 || (bottom && !m.field) {
        top_edge(pic, g, &m, &open);
    }
    inner(pic, g, &m, false);
}

/// The left edge of macroblock `g`, luma and chroma, each line against the macroblock holding
/// the sample left of it: beside a pair of its own kind, one macroblock holds them all.
fn left_edge(pic: &mut Current, g: usize, m: &MbInfo, open: &dyn Fn(&Current, usize) -> bool) {
    let w = pic.mbs_x;
    let left_top = ((g / w) & !1) * w + g % w - 1;
    if pic.mb(left_top).field == m.field {
        left_edge_alike(pic, g, m, open);
        return;
    }
    let width = pic.planes.width;
    let (first, stride) = pic.place(g, width, 16);
    let (x0, line0, dy) = (first % width, first / width, stride / width);
    let offsets = (m.filter.1, m.filter.2);
    let luma_base = pic.planes.base(width, 16);
    let mut luma_bs = [0u8; 16];
    for (k, bs) in luma_bs.iter_mut().enumerate() {
        let y = line0 + dy * k;
        let (pn, prow) = mb_at(pic, x0 - 1, y);
        if !open(pic, pn) {
            continue;
        }
        let p = pic.mb(pn);
        *bs = edge_bs(
            pic,
            (pn, &p),
            (g, m),
            (4 * (prow / 4) + 3, 4 * (k / 4)),
            true,
        );
        if *bs == 0 {
            continue;
        }
        let (bt, ab) = line_params(*bs, (qp(&p) + qp(m) + 1) >> 1, offsets);
        let at = held(y * width + x0 - 4, luma_base);
        if let Some(line) = pic
            .planes
            .y
            .get_mut(at..)
            .and_then(<[u8]>::first_chunk_mut::<8>)
        {
            filter::luma_one(line, bt, ab);
        }
    }
    // Chroma line k takes the bS of the luma line of the same field it sits beside (8.7.2).
    let cwidth = width / 2;
    let (cfirst, cstride) = pic.place(g, cwidth, 8);
    let (cx0, cline0, cdy) = (cfirst % cwidth, cfirst / cwidth, cstride / cwidth);
    for k in 0..8 {
        let luma = if m.field { 2 * k } else { 4 * (k / 2) + k % 2 };
        let bs = luma_bs.get(luma).copied().unwrap_or(0);
        if bs == 0 {
            continue;
        }
        let (pn, _) = mb_at(pic, x0 - 1, line0 + dy * luma);
        let p = pic.mb(pn);
        let y = cline0 + cdy * k;
        let base = pic.planes.base(cwidth, 8);
        for comp in 0..2 {
            let (bt, ab) = line_params(bs, chroma_qp_av(&p, m, comp), offsets);
            let plane = if comp == 0 {
                &mut pic.planes.cb
            } else {
                &mut pic.planes.cr
            };
            let at = held(y * cwidth + cx0 - 2, base);
            if let Some(line) = plane.get_mut(at..).and_then(<[u8]>::first_chunk_mut::<4>) {
                filter::chroma_one(line, bt, ab);
            }
        }
    }
}

/// The left edge of macroblock `g` beside a pair of its own kind, frame macroblocks or field
/// ones: every line's sample to the left lies in the macroblock of that pair in the same place
/// (a frame macroblock's lines in the one at its height, a field macroblock's in the one of
/// its parity), at the same line of it, so the edge is filtered whole, as a frame's.
fn left_edge_alike(
    pic: &mut Current,
    g: usize,
    m: &MbInfo,
    open: &dyn Fn(&Current, usize) -> bool,
) {
    let width = pic.planes.width;
    let (first, stride) = pic.place(g, width, 16);
    let (x0, line0) = (first % width, first / width);
    let (pn, _) = mb_at(pic, x0 - 1, line0);
    if !open(pic, pn) {
        return;
    }
    let p = pic.mb(pn);
    let bs: [u8; 4] =
        std::array::from_fn(|q| edge_bs(pic, (pn, &p), (g, m), (4 * q + 3, 4 * q), true));
    if bs == [0; 4] {
        return;
    }
    let offsets = (m.filter.1, m.filter.2);
    let e = edge(bs, [(qp(&p) + qp(m) + 1) >> 1; 2], offsets, false);
    let held_first = held(first, pic.planes.base(width, 16));
    luma(&mut pic.planes.y, held_first, stride, true, &e);
    let (cfirst, cstride) = pic.place(g, width / 2, 8);
    let cfirst = held(cfirst, pic.planes.base(width / 2, 8));
    let e = edge(
        bs,
        [0, 1].map(|comp| chroma_qp_av(&p, m, comp)),
        offsets,
        true,
    );
    let planes = &mut pic.planes;
    chroma(&mut planes.cb, &mut planes.cr, cfirst, cstride, true, &e);
}

/// The top edge of macroblock `g`: against the macroblock above in its own lines, or for a
/// frame macroblock topping a pair under a field pair, against each field macroblock of that
/// pair in turn, on that field's lines.
fn top_edge(pic: &mut Current, g: usize, m: &MbInfo, open: &dyn Fn(&Current, usize) -> bool) {
    let w = pic.mbs_x;
    let width = pic.planes.width;
    let (first, stride) = pic.place(g, width, 16);
    let (x0, line0) = (first % width, first / width);
    let row = g / w;
    let above_field = row >= 2 && pic.mb(g - 2 * w).field;
    // (the macroblock above, the line of its p0 in it, the first line of q0, the line step)
    let passes: Vec<(usize, usize, usize, usize)> =
        if !m.field && row.is_multiple_of(2) && above_field {
            vec![(g - 2 * w, 15, line0, 2), (g - w, 15, line0 + 1, 2)]
        } else {
            let dy = stride / width;
            let (pn, prow) = mb_at(pic, x0, line0 - dy);
            vec![(pn, prow, line0, dy)]
        };
    for (pn, prow, q_line, step) in passes {
        if !open(pic, pn) {
            continue;
        }
        let p = pic.mb(pn);
        let bs: [u8; 4] =
            std::array::from_fn(|c| edge_bs(pic, (pn, &p), (g, m), (4 * (prow / 4) + c, c), false));
        if bs == [0; 4] {
            continue;
        }
        let offsets = (m.filter.1, m.filter.2);
        let e = edge(bs, [(qp(&p) + qp(m) + 1) >> 1; 2], offsets, false);
        let q0 = held(q_line * width + x0, pic.planes.base(width, 16));
        luma(&mut pic.planes.y, q0, step * width, false, &e);
        let cwidth = width / 2;
        // Chroma's first line of q0: the luma line's, halved within its field.
        let c_line = (q_line - q_line % step) / 2 + q_line % step;
        let e = edge(
            bs,
            [0, 1].map(|comp| chroma_qp_av(&p, m, comp)),
            offsets,
            true,
        );
        let q0 = held(c_line * cwidth + x0 / 2, pic.planes.base(cwidth, 8));
        let planes = &mut pic.planes;
        chroma(&mut planes.cb, &mut planes.cr, q0, step * cwidth, false, &e);
    }
}

/// The inner edges of macroblock `g`, vertical or horizontal, luma and chroma, on its own
/// lines.
fn inner(pic: &mut Current, g: usize, m: &MbInfo, vertical: bool) {
    let width = pic.planes.width;
    let (first, stride) = pic.place(g, width, 16);
    let (cfirst, cstride) = pic.place(g, width / 2, 8);
    let first = held(first, pic.planes.base(width, 16));
    let cfirst = held(cfirst, pic.planes.base(width / 2, 8));
    let edges: &[usize] = if m.transform_8x8 { &[2] } else { &[1, 2, 3] };
    let origin = strength::origin(pic, g);
    let uniform = !m.kind.intra() && strength::uniform(pic, origin);
    let offsets = (m.filter.1, m.filter.2);
    for &k in edges {
        let bs = strength::strengths(pic, (m, origin), m, (vertical, k), uniform);
        if bs == [0; 4] {
            continue;
        }
        let e = edge(bs, [qp(m); 2], offsets, false);
        let q0 = if vertical {
            first + 4 * k
        } else {
            first + 4 * k * stride
        };
        luma(&mut pic.planes.y, q0, stride, vertical, &e);
        if k != 2 {
            continue;
        }
        let e = edge(
            bs,
            [0, 1].map(|comp| chroma_qp_av(m, m, comp)),
            offsets,
            true,
        );
        let q0 = if vertical {
            cfirst + 4
        } else {
            cfirst + 4 * cstride
        };
        let planes = &mut pic.planes;
        chroma(&mut planes.cb, &mut planes.cr, q0, cstride, vertical, &e);
    }
}
