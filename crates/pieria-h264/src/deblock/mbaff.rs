//! The deblocking filter of MBAFF frames (ITU-T H.264, 8.7 with `MbaffFrameFlag` 1): pair by
//! pair in address order, each field macroblock filtered on its own lines (every other line of
//! its pair), and the edges between a frame macroblock and a field pair taken line by line:
//! across a left edge each line meets the macroblock of the other pair holding the sample to
//! its left, and the top edge of a frame pair under a field pair is filtered twice, once for
//! each field (8.7.1). Such mixed edges filter with bS 1 at least (8.7.2.1).

use super::filter::{self, LUMA_LINES};
use super::{Table, chroma, chroma_qp_av, lanes, luma, qp, strength, thresholds};
use crate::picture::{Current, Kind, MbInfo, held};
use crate::sample::Kept;
use crate::tables::chroma_qpc;

/// Runs the deblocking filter over grid rows `range` of an MBAFF frame, two to a pair row, in
/// address order; the pair rows above must have been filtered already.
pub(super) fn rows<S: Kept>(pic: &mut Current, range: std::ops::Range<usize>) {
    let w = pic.mbs_x;
    let mut table = None;
    for pair_row in range.start / 2..range.end.div_ceil(2) {
        for x in 0..w {
            for half in 0..2 {
                macroblock::<S>(pic, (x, 2 * pair_row + half), &mut table);
            }
        }
    }
}

/// Where a macroblock's samples lie in the planes as held: its first luma sample and the
/// distance between its luma lines, and the same of chroma ([`Current::place`]).
struct Lines {
    luma: (usize, usize),
    chroma: (usize, usize),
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

/// Filters the macroblock in column `column` and row `row` of the grid: its left edge, its
/// inner vertical edges, its top edge (twice in field mode for a frame macroblock under a field
/// pair), then its inner horizontal edges, each luma then chroma. Luma and chroma are apart, so
/// each sees the order of 8.7.
///
/// Its inner edges lie on its own lines, a field macroblock's every other line of its pair, and
/// are filtered as a frame's macroblock's are. So is an outer edge whose macroblock across is
/// the one beside it in the grid, line for line: the left one beside a pair of its own kind,
/// a frame macroblock's top one under a frame macroblock, and a field macroblock's under the
/// field macroblock of its parity. The strengths of all of those are
/// worked out together ([`strength::macroblock_under`]); the other outer edges go line by line or
/// field by field ([`left_edge`], [`top_edge`]). `table` holds the thresholds of the last
/// macroblock's slice.
fn macroblock<S: Kept>(
    pic: &mut Current,
    (column, row): (usize, usize),
    table: &mut Option<Table>,
) {
    let w = pic.mbs_x;
    let g = row * w + column;
    let m = pic.mb(g);
    if m.kind == Kind::None || m.filter.0 == 1 {
        return;
    }
    let offsets = (m.filter.1, m.filter.2);
    let table = match table {
        Some(t) if t.offsets == offsets => t,
        other => other.insert(Table::new(offsets)),
    };
    let open = |pic: &Current, n: usize| {
        let o = pic.mb(n);
        o.kind != Kind::None && (m.filter.0 != 2 || o.slice == m.slice)
    };
    let bottom = row % 2 == 1;
    // A pair of the macroblock's own kind to its left: each line's sample to the left lies in
    // the macroblock of that pair in the same place, at the same line of it.
    let left_alike = column != 0 && pic.mb((row & !1) * w + column - 1).field == m.field;
    // A frame macroblock under a frame macroblock, of its own pair or the last of the pair
    // above; or a field macroblock under the one of its parity in a field pair, two rows up in
    // the grid, whose lines are the ones before its own.
    let over_field = row >= 2 && pic.mb((row & !1) * w + column - 2 * w).field;
    let top_alike = if m.field {
        over_field
    } else {
        bottom || (row >= 2 && !over_field)
    };
    let up = if m.field { 2 } else { 1 };
    // Where nothing filters at the macroblock's QPs its inner edges are left out, and so is such
    // an outer edge where nothing does at those of the macroblock across either.
    let quiet = table.idle(&m);
    let across = |alike: bool, n: usize| {
        let other = pic.mbs.get(n).filter(|_| alike)?;
        let filtered = other.kind != Kind::None
            && (m.filter.0 != 2 || other.slice == m.slice)
            && !(quiet && table.idle(other));
        filtered.then_some(other)
    };
    let outer = [
        across(left_alike, g.wrapping_sub(1)),
        across(top_alike, g.wrapping_sub(up * w)),
    ];
    let above = (4 * row).wrapping_sub(4 * up - 3);
    let mut bs = strength::macroblock_under(pic, (&m, (4 * column, 4 * row), above), outer);
    if quiet {
        bs = bs.map(|[first, ..]| [first, [0; 4], [0; 4], [0; 4]]);
    }
    let [left, top] = outer.map(|p| p.copied().unwrap_or(m));
    let [vertical, horizontal] = &bs;
    let width = pic.planes.width;
    let (first, stride) = pic.place(g, width, 16);
    let (cfirst, cstride) = pic.place(g, width / 2, 8);
    let lines = Lines {
        luma: (held(first, pic.planes.base(width, 16)), stride),
        chroma: (held(cfirst, pic.planes.base(width / 2, 8)), cstride),
    };
    if column != 0 && !left_alike {
        left_edge::<S>(pic, g, &m, &open);
    }
    edges::<S>(pic, &lines, (&m, &left), vertical, table, true);
    if !top_alike && (row >= 2 || (bottom && !m.field)) {
        top_edge::<S>(pic, g, &m, &open, table);
    }
    edges::<S>(pic, &lines, (&m, &top), horizontal, table, false);
}

/// Filters the vertical or the horizontal edges of macroblock `q`, whose samples lie at `at`,
/// with strengths `bs` by edge: the first against macroblock `p` across it, the others inside
/// `q`. Luma, then both chroma components at every other edge.
fn edges<S: Kept>(
    pic: &mut Current,
    at: &Lines,
    (q, p): (&MbInfo, &MbInfo),
    bs: &[[u8; 4]; 4],
    table: &Table,
    vertical: bool,
) {
    // Most edges have nothing to filter: what one needs is worked out only once it has.
    for (k, &b) in bs.iter().enumerate() {
        if b != [0; 4] {
            edge::<S>(pic, at, (q, p), (k, b), table, vertical);
        }
    }
}

/// Filters edge `k` of [`edges`], whose strengths are `b`.
#[inline(never)]
fn edge<S: Kept>(
    pic: &mut Current,
    at: &Lines,
    (q, p): (&MbInfo, &MbInfo),
    (k, b): (usize, [u8; 4]),
    table: &Table,
    vertical: bool,
) {
    let ((first, stride), (cfirst, cstride)) = (at.luma, at.chroma);
    let alike = k != 0 || (qp(p) == qp(q) && p.chroma_offsets == q.chroma_offsets);
    let e = if alike {
        lanes(b, [table.at(qp(q)); 2], false)
    } else {
        lanes(b, [table.at((qp(p) + qp(q) + 1) >> 1); 2], false)
    };
    let (q0, c0) = if vertical {
        (first + 4 * k, cfirst + 2 * k)
    } else {
        (first + 4 * k * stride, cfirst + 2 * k * cstride)
    };
    luma::<S>(pic, q0, stride, vertical, &e);
    if k % 2 == 1 {
        return;
    }
    let across = [0, 1].map(|comp| {
        if alike {
            let offset = q.chroma_offsets.get(comp).copied().unwrap_or(0);
            table.at(chroma_qpc::<S>(qp(q), i32::from(offset)))
        } else {
            table.at(chroma_qp_av::<S>(p, q, comp))
        }
    });
    chroma::<S>(pic, c0, cstride, vertical, &lanes(b, across, true));
}

/// The left edge of macroblock `g` beside a pair of the other kind, luma and chroma, each line
/// against the macroblock holding the sample left of it.
fn left_edge<S: Kept>(
    pic: &mut Current,
    g: usize,
    m: &MbInfo,
    open: &dyn Fn(&Current, usize) -> bool,
) {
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
        let [plane, ..] = S::planes_mut(&mut pic.planes);
        if let Some(line) = plane.get_mut(at..).and_then(<[S]>::first_chunk_mut::<8>) {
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
            let (bt, ab) = line_params(bs, chroma_qp_av::<S>(&p, m, comp), offsets);
            let [_, cb, cr] = S::planes_mut(&mut pic.planes);
            let plane = if comp == 0 { cb } else { cr };
            let at = held(y * cwidth + cx0 - 2, base);
            if let Some(line) = plane.get_mut(at..).and_then(<[S]>::first_chunk_mut::<4>) {
                filter::chroma_one(line, bt, ab);
            }
        }
    }
}

/// The top edge of macroblock `g` where the macroblock above isn't a frame macroblock over a
/// frame macroblock: against the macroblock above in its own lines, or for a frame macroblock
/// topping a pair under a field pair, against each field macroblock of that pair in turn, on
/// that field's lines.
fn top_edge<S: Kept>(
    pic: &mut Current,
    g: usize,
    m: &MbInfo,
    open: &dyn Fn(&Current, usize) -> bool,
    table: &Table,
) {
    let w = pic.mbs_x;
    let width = pic.planes.width;
    let (first, stride) = pic.place(g, width, 16);
    let (x0, line0) = (first % width, first / width);
    let row = g / w;
    let above_field = row >= 2 && pic.mb(g - 2 * w).field;
    // (the macroblock above, the line of its p0 in it, the first line of q0, the line step)
    let (passes, count) = if !m.field && row.is_multiple_of(2) && above_field {
        ([(g - 2 * w, 15, line0, 2), (g - w, 15, line0 + 1, 2)], 2)
    } else {
        let dy = stride / width;
        let (pn, prow) = mb_at(pic, x0, line0 - dy);
        ([(pn, prow, line0, dy); 2], 1)
    };
    for (pn, prow, q_line, step) in passes.into_iter().take(count) {
        if !open(pic, pn) {
            continue;
        }
        let p = pic.mb(pn);
        let bs: [u8; 4] =
            std::array::from_fn(|c| edge_bs(pic, (pn, &p), (g, m), (4 * (prow / 4) + c, c), false));
        if bs == [0; 4] {
            continue;
        }
        let e = lanes(bs, [table.at((qp(&p) + qp(m) + 1) >> 1); 2], false);
        let q0 = held(q_line * width + x0, pic.planes.base(width, 16));
        luma::<S>(pic, q0, step * width, false, &e);
        let cwidth = width / 2;
        // Chroma's first line of q0: the luma line's, halved within its field.
        let c_line = (q_line - q_line % step) / 2 + q_line % step;
        let across = [0, 1].map(|comp| table.at(chroma_qp_av::<S>(&p, m, comp)));
        let e = lanes(bs, across, true);
        let q0 = held(c_line * cwidth + x0 / 2, pic.planes.base(cwidth, 8));
        chroma::<S>(pic, q0, step * cwidth, false, &e);
    }
}
