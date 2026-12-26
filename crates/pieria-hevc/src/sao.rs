//! Sample adaptive offset (ITU-T H.265, 8.7.3): each coding tree block's samples, after
//! deblocking, moved by a band offset or an edge offset as its parameters say. The offsets are
//! worked out from the planes the picture is decoded in and written to the picture others read,
//! so every sample is compared with its neighbours as deblocking left them.

use std::ops::Range;

use pieria_headers::hevc::{Pps, Sps};

use crate::finished::Planes;
use crate::layout::Layout;
use crate::picture::{Cell, Current, NO_SLICE, Sao};
use crate::plane::{Plane, Sample, Samples, lines, lines_mut};
use crate::shared::Filled;
use crate::simd;

/// `hPos` and `vPos` by `SaoEoClass` (table 8-13): the two neighbours an edge offset compares
/// a sample with.
pub(crate) const NEIGHBOURS: [[[i32; 2]; 2]; 4] = [
    [[-1, 0], [1, 0]],
    [[0, -1], [0, 1]],
    [[-1, -1], [1, 1]],
    [[1, -1], [-1, 1]],
];

/// What the filter reads besides the picture.
pub(crate) struct SampleOffset<'a> {
    pub(crate) lay: &'a Layout,
    pub(crate) sps: &'a Sps,
    pub(crate) pps: &'a Pps,
}

impl SampleOffset<'_> {
    /// Writes luma lines `ys` of `pic` and chroma's lines beside them to the picture others
    /// read, each coding tree block's offsets applied. The lines above must be there already.
    pub(crate) fn run(&self, pic: &Current, ys: Range<usize>) {
        let Some(out) = &pic.out else {
            return;
        };
        let [luma, cb, cr] = &pic.planes;
        let [w, cw] = [luma.width, cb.width];
        let ends = [ys.end * w, ys.end / 2 * cw, ys.end / 2 * cw];
        match (&out.planes, &luma.samples, &cb.samples, &cr.samples) {
            (Planes::Bytes(to), Samples::Bytes(y), Samples::Bytes(u), Samples::Bytes(v)) => {
                filled(to, ends, |to| self.write(pic, [y, u, v], to, &ys));
            }
            (Planes::Words(to), Samples::Words(y), Samples::Words(u), Samples::Words(v)) => {
                filled(to, ends, |to| self.write(pic, [y, u, v], to, &ys));
            }
            _ => {}
        }
    }

    /// [`SampleOffset::run`] from the samples `src` of `pic`'s planes to `out`, the lines `ys`
    /// of the picture others read.
    fn write<S: Sample>(
        &self,
        pic: &Current,
        [y, cb, cr]: [&[S]; 3],
        [to_y, to_cb, to_cr]: [&mut [S]; 3],
        ys: &Range<usize>,
    ) {
        let [luma, plane_cb, plane_cr] = &pic.planes;
        let halves = ys.start / 2..ys.end / 2;
        let mut parts = [
            Part::new(luma, y, to_y, ys.clone()),
            Part::new(plane_cb, cb, to_cb, halves.clone()),
            Part::new(plane_cr, cr, to_cr, halves),
        ];
        if !self.sps.sample_adaptive_offset_enabled {
            for p in &mut parts {
                p.copy_all();
            }
            return;
        }
        let (log2, wide) = (self.lay.ctb_log2, self.lay.ctbs_wide);
        // Samples left as they are can only be there with PCM or lossless coding units.
        let exempt = self.pps.transquant_bypass_enabled
            || self.sps.pcm.is_some_and(|p| p.pcm_loop_filter_disabled);
        for row in ys.start >> log2..ys.end.div_ceil(1 << log2) {
            for rs in row * wide..(row + 1) * wide {
                let sao = pic.sao.get(rs).copied().unwrap_or_default();
                let crossing = if sao.kind == [0; 3] {
                    [[false; 3]; 3]
                } else {
                    self.crossing(pic, rs)
                };
                for (c, part) in parts.iter_mut().enumerate() {
                    let Some(b) = self.block(rs, c, part.ys.clone()) else {
                        continue;
                    };
                    let plain = sao.kind.get(c).is_none_or(|&kind| kind == 0);
                    if !plain {
                        part.copy_waiting(b.x, &b);
                        offset(part, &b, &sao, crossing, pic.bit_depth);
                        if exempt {
                            restore(pic, part, &b);
                        }
                        part.waiting = b.x + b.w;
                    }
                    if b.x + b.w == part.plane.width {
                        part.copy_waiting(b.x + b.w, &b);
                        part.waiting = 0;
                    }
                }
            }
        }
    }

    /// For each of the nine coding tree blocks around `rs` (itself in the middle), whether
    /// edge offsets of `rs` may read its samples: it is in the picture, and the offsets may
    /// cross between the two blocks' slices and tiles.
    fn crossing(&self, pic: &Current, rs: usize) -> [[bool; 3]; 3] {
        let wide = self.lay.ctbs_wide;
        let (x, y) = ((rs % wide) as i32, (rs / wide) as i32);
        let slice = |at: usize| pic.ctb_slice.get(at).copied().unwrap_or(NO_SLICE);
        let across = |at: usize| pic.slice_of(at).is_some_and(|s| s.filter_across);
        let tiles_cross = self
            .pps
            .tiles
            .as_ref()
            .is_none_or(|t| t.loop_filter_across_tiles_enabled);
        let mut out = [[false; 3]; 3];
        for (dy, row) in out.iter_mut().enumerate() {
            for (dx, ok) in row.iter_mut().enumerate() {
                let (nx, ny) = (x + dx as i32 - 1, y + dy as i32 - 1);
                if nx < 0 || ny < 0 || nx as usize >= wide || ny as usize >= self.lay.ctbs_high {
                    continue;
                }
                let n = ny as usize * wide + nx as usize;
                if slice(n) == NO_SLICE {
                    continue;
                }
                // Between slices, the later of the two decides.
                let ts = |at: usize| self.lay.rs_to_ts.get(at).copied().unwrap_or(0);
                let later = if ts(n) < ts(rs) { rs } else { n };
                let slices = slice(n) == slice(rs) || across(later);
                let tiles = self.lay.tile_of(n) == self.lay.tile_of(rs) || tiles_cross;
                *ok = slices && tiles;
            }
        }
        out
    }

    /// The part in lines `ys` of coding tree block `rs`'s component `c`.
    fn block(&self, rs: usize, c: usize, ys: Range<usize>) -> Option<Block> {
        let sub = u32::from(c > 0);
        let log2 = self.lay.ctb_log2 - sub;
        let (wide, high) = (self.lay.width >> sub, self.lay.height >> sub);
        let (x, y) = (
            (rs % self.lay.ctbs_wide) << log2,
            (rs / self.lay.ctbs_wide) << log2,
        );
        let (from, to) = (ys.start.max(y), ys.end.min(y + (1 << log2)));
        (from < to && x < wide).then(|| Block {
            c,
            x,
            w: (1 << log2).min(wide - x),
            from,
            to,
            top: from == y,
            bottom: to == y + (1 << log2) || to == high,
            cut: [x + (1 << log2) > wide, y + (1 << log2) > high],
        })
    }
}

/// Has `write` fill in the numbers of the planes `to` up to `ends`.
fn filled<S: Sample>(to: &[Filled<S>; 3], ends: [usize; 3], write: impl FnOnce([&mut [S]; 3])) {
    let ([y, cb, cr], [y_end, cb_end, cr_end]) = (to, ends);
    y.fill(y_end, |_, y| {
        cb.fill(cb_end, |_, cb| {
            cr.fill(cr_end, |_, cr| write([y, cb, cr]));
        });
    });
}

/// Lines of one component: where the filter reads them and where it writes them.
struct Part<'a, S> {
    /// The plane they are read from, and its samples.
    plane: &'a Plane,
    src: &'a [S],
    /// Where they go, starting at the first of them.
    out: &'a mut [S],
    ys: Range<usize>,
    /// The first column of the coding tree blocks before this one that are still to be copied
    /// as they are.
    waiting: usize,
}

impl<'a, S: Sample> Part<'a, S> {
    fn new(plane: &'a Plane, src: &'a [S], out: &'a mut [S], ys: Range<usize>) -> Self {
        debug_assert_eq!(out.len(), ys.len() * plane.width, "lines missing above");
        Self {
            plane,
            src,
            out,
            ys,
            waiting: 0,
        }
    }

    /// Where sample (`x`, `y`) lies in `src` and in `out`.
    fn at(&self, x: usize, y: usize) -> (usize, usize) {
        let to = (y - self.ys.start) * self.plane.width + x;
        (self.plane.at(x, y), to)
    }

    /// Copies `n` samples from (`x`, `y`) on as they are.
    fn copy(&mut self, x: usize, y: usize, n: usize) {
        let (from, to) = self.at(x, y);
        if let (Some(to), Some(from)) = (self.out.get_mut(to..to + n), self.src.get(from..from + n))
        {
            to.copy_from_slice(from);
        }
    }

    /// Copies the columns waiting, those before column `x`, in the lines of `b`.
    fn copy_waiting(&mut self, x: usize, b: &Block) {
        let (from, to) = self.at(self.waiting, b.from);
        let (n, stride) = (x - self.waiting, self.plane.width);
        if n == 0 {
            return;
        }
        // Whole lines are one run of samples.
        let (w, stride, lines) = if n == stride {
            let all = n * (b.to - b.from);
            (all, all, 1)
        } else {
            (n, stride, b.to - b.from)
        };
        let area = Area {
            at: from,
            to,
            stride,
            w,
            lines,
        };
        simd::copy_lines(self.src, self.out, area);
    }

    /// Copies every line as it is.
    fn copy_all(&mut self) {
        let (from, _) = self.at(0, self.ys.start);
        if let Some(from) = self.src.get(from..from + self.out.len()) {
            simd::copy(from, self.out);
        }
    }
}

/// Writes `b`'s samples, offset as `sao` says; `crossing` tells which coding tree
/// blocks around its own edge offsets may read.
fn offset<S: Sample>(
    part: &mut Part<'_, S>,
    b: &Block,
    sao: &Sao,
    crossing: [[bool; 3]; 3],
    depth: u32,
) {
    let (Some(&kind), Some(&band), Some(&class), Some(&offsets)) = (
        sao.kind.get(b.c),
        sao.band.get(b.c),
        sao.class.get(b.c),
        sao.offsets.get(b.c),
    ) else {
        return;
    };
    let ((at, to), stride) = (part.at(b.x, b.from), part.plane.width);
    let (s, d) = (part.src, &mut *part.out);
    match kind {
        0 => {}
        1 => band_offset(s, at, d, to, stride, b, (band, offsets), depth),
        _ => edge_offset(s, at, d, to, stride, b, (class, offsets), (crossing, depth)),
    }
}

/// A component of a coding tree block, or some of its lines.
struct Block {
    c: usize,
    /// Its first column, its width, and its lines, in samples of the component.
    x: usize,
    w: usize,
    from: usize,
    to: usize,
    /// Whether the lines start at the block's top, and end at its bottom or the picture's.
    top: bool,
    bottom: bool,
    /// Whether the picture ends inside the block, across and down.
    cut: [bool; 2],
}

/// A band offset (8-414 and 8-415): four bands of sample values from `position`, each with its
/// offset.
#[allow(
    clippy::too_many_arguments,
    reason = "two planes and where to work in them"
)]
fn band_offset<S: Sample>(
    src: &[S],
    at: usize,
    out: &mut [S],
    to: usize,
    stride: usize,
    b: &Block,
    (position, offsets): (u8, [i16; 4]),
    bit_depth: u32,
) {
    let area = Area {
        at,
        to,
        stride,
        w: b.w,
        lines: b.to - b.from,
    };
    simd::band_lines(src, out, area, position, offsets, bit_depth);
}

/// [`band_line`] for the samples of `area`. The twin of [`simd::band_lines`].
pub(crate) fn band_lines<S: Sample>(
    src: &[S],
    out: &mut [S],
    area: Area,
    position: u8,
    offsets: [i16; 4],
    bit_depth: u32,
) {
    let to = lines_mut(out, area.to, area.stride, area.w);
    let from = lines(src, area.at, area.stride, area.w);
    for (out, src) in to.zip(from).take(area.lines) {
        band_line(src, out, position, offsets, bit_depth);
    }
}

/// [`band_offset`] for a line.
pub(crate) fn band_line<S: Sample>(
    s: &[S],
    out: &mut [S],
    position: u8,
    [o0, o1, o2, o3]: [i16; 4],
    bit_depth: u32,
) {
    let shift = bit_depth - 5;
    let most = (1i16 << bit_depth) - 1;
    for (o, &s) in out.iter_mut().zip(s) {
        let v = s.short();
        // How many bands past the first offset's, the last band followed by the first.
        let band = ((v >> shift) - i16::from(position)) & 31;
        // A pick of each offset by a mask, which the compiler turns into vectors.
        let pick = |of: i16, offset: i16| offset & -i16::from(band == of);
        let offset = pick(0, o0) | pick(1, o1) | pick(2, o2) | pick(3, o3);
        *o = S::from_short((v + offset).clamp(0, most));
    }
}

/// An edge offset (8-411 to 8-413): each sample compared with two neighbours along `class`'s
/// direction, and offset by whether it is a valley, a peak or a step.
#[allow(
    clippy::too_many_arguments,
    reason = "two planes and where to work in them"
)]
fn edge_offset<S: Sample>(
    src: &[S],
    at: usize,
    out: &mut [S],
    to: usize,
    stride: usize,
    b: &Block,
    (class, offsets): (u8, [i16; 4]),
    (crossing, bit_depth): ([[bool; 3]; 3], u32),
) {
    let most = (1i16 << bit_depth) - 1;
    let sides = NEIGHBOURS
        .get(usize::from(class))
        .copied()
        .unwrap_or_default();
    let count = b.to - b.from;
    // Whether each neighbour of the first column of a line, of those between, and of the last may
    // be read: a neighbour above or below the block, or beside it, is another block's.
    let reach = |line: usize| {
        let mut may = [true; 3];
        for [dx, dy] in sides {
            let row = match dy {
                -1 if b.top && line == 0 => 0,
                1 if b.bottom && line == count - 1 => 2,
                _ => 1,
            };
            let row = if row == 2 && b.cut[1] {
                [false; 3]
            } else {
                crossing.get(row).copied().unwrap_or_default()
            };
            may[0] &= if dx < 0 { row[0] } else { row[1] };
            may[1] &= row[1];
            may[2] &= if dx > 0 { row[2] && !b.cut[0] } else { row[1] };
        }
        may
    };
    let away = sides.map(|[dx, dy]| dy as isize * stride as isize + dx as isize);
    // The lines between the first and the last all reach the same, and mostly those two as well.
    let last = count - 1;
    let [above, inner, below] = [0, last.min(1), last].map(reach);
    let groups = if above == inner && inner == below {
        [(0..count, inner), (0..0, inner), (0..0, inner)]
    } else {
        [(0..1, above), (1..last, inner), (last.max(1)..count, below)]
    };
    for (lines, may) in groups.into_iter().filter(|(lines, _)| !lines.is_empty()) {
        // Columns that may be offset: those between with the first and the last where these may
        // be too, or else the first alone and the last alone.
        let [first, between, last] = may;
        let runs = if between {
            [usize::from(!first)..b.w - usize::from(!last), 0..0]
        } else {
            [0..usize::from(first), b.w - usize::from(last)..b.w]
        };
        if may != [true; 3] {
            let rows = lines_mut(out, to, stride, b.w).zip(self::lines(src, at, stride, b.w));
            for (out, src) in rows.take(lines.end).skip(lines.start) {
                out.copy_from_slice(src);
            }
        }
        for run in runs.into_iter().filter(|run| !run.is_empty()) {
            let start = lines.start * stride + run.start;
            let area = Area {
                at: at + start,
                to: to + start,
                stride,
                w: run.len(),
                lines: lines.len(),
            };
            simd::edge_lines(src, out, area, away, offsets, most);
        }
    }
}

/// Lines of samples to offset or copy: where the first begins in what is read and in what is
/// written, how far apart they are, how long and how many.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Area {
    pub(crate) at: usize,
    pub(crate) to: usize,
    pub(crate) stride: usize,
    pub(crate) w: usize,
    pub(crate) lines: usize,
}

impl Area {
    /// Line `line` of `src`, its two neighbours, which lie `away` from it, and its place in
    /// `out`; None where one isn't whole.
    #[inline(always)]
    pub(crate) fn line<'a, 'b, S>(
        &self,
        line: usize,
        src: &'a [S],
        out: &'b mut [S],
        away: [isize; 2],
    ) -> Option<([&'a [S]; 3], &'b mut [S])> {
        let first = self.at + line * self.stride;
        let get = |away: isize| {
            let from = first.checked_add_signed(away)?;
            src.get(from..from + self.w)
        };
        let near = [get(0)?, get(away[0])?, get(away[1])?];
        let to = self.to + line * self.stride;
        Some((near, out.get_mut(to..to + self.w)?))
    }
}

/// [`edge_line`] for the samples of `area`, whose neighbours lie `away` from them. The twin of
/// [`simd::edge_lines`].
pub(crate) fn edge_lines<S: Sample>(
    src: &[S],
    out: &mut [S],
    area: Area,
    away: [isize; 2],
    offsets: [i16; 4],
    most: i16,
) {
    for line in 0..area.lines {
        if let Some((near, out)) = area.line(line, src, out, away) {
            edge_line(near, out, offsets, most);
        }
    }
}

/// [`edge_offset`] for samples `s` whose neighbours are `n0` and `n1`. The twin of
/// [`simd::edge_line`].
pub(crate) fn edge_line<S: Sample>(
    [s, n0, n1]: [&[S]; 3],
    out: &mut [S],
    [valley, up, down, peak]: [i16; 4],
    most: i16,
) {
    let sign = |a: S, b: S| i16::from(a > b) - i16::from(a < b);
    for (((o, &v), &a), &b) in out.iter_mut().zip(s).zip(n0).zip(n1) {
        let e = sign(v, a) + sign(v, b);
        // A pick of each offset by a mask, which the compiler turns into vectors.
        let pick = |of: i16, offset: i16| offset & -i16::from(e == of);
        let offset = pick(-2, valley) | pick(-1, up) | pick(1, down) | pick(2, peak);
        *o = S::from_short((v.short() + offset).clamp(0, most));
    }
}

/// Puts back the samples of `b` that the loop filters leave as they are: in a PCM coding unit
/// with its loop filter off, or a lossless one.
fn restore<S: Sample>(pic: &Current, part: &mut Part<'_, S>, b: &Block) {
    let unit = 4 >> usize::from(b.c > 0);
    for y in b.from..b.to {
        for x in (b.x..b.x + b.w).step_by(unit) {
            if pic.cells.get(x / unit, y / unit).has(Cell::UNFILTERED) {
                part.copy(x, y, unit);
            }
        }
    }
}

#[cfg(test)]
mod tests;
