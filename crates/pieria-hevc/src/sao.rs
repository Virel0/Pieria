//! Sample adaptive offset (ITU-T H.265, 8.7.3): each coding tree block's samples, after
//! deblocking, moved by a band offset or an edge offset as its parameters say. The offsets are
//! worked out from the planes the picture is decoded in and written to the finished picture's,
//! so every sample is compared with its neighbours as deblocking left them.

use std::ops::Range;

use pieria_headers::hevc::{Pps, Sps};

use crate::layout::Layout;
use crate::picture::{Cell, Current, NO_SLICE, Sao};
use crate::plane::{Sample, Samples, lines, lines_mut};

/// `hPos` and `vPos` by `SaoEoClass` (table 8-13): the two neighbours an edge offset compares
/// a sample with.
const NEIGHBOURS: [[[i32; 2]; 2]; 4] = [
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
    /// Copies luma lines `ys` of `pic` and chroma's lines beside them to the finished picture,
    /// each coding tree block's offsets applied.
    pub(crate) fn run(&self, pic: &mut Current, ys: Range<usize>) {
        for c in 0..3 {
            let sub = usize::from(c > 0);
            let (from, to) = (ys.start >> sub, ys.end >> sub);
            if let (Some(out), Some(src)) = (pic.out.get_mut(c), pic.planes.get(c)) {
                let n = (to - from) * src.width;
                out.samples
                    .copy(out.at(0, from), &src.samples, src.at(0, from), n);
            }
        }
        if !self.sps.sample_adaptive_offset_enabled {
            return;
        }
        let (log2, wide) = (self.lay.ctb_log2, self.lay.ctbs_wide);
        // Samples left as they are can only be there with PCM or lossless coding units.
        let exempt = self.pps.transquant_bypass_enabled
            || self.sps.pcm.is_some_and(|p| p.pcm_loop_filter_disabled);
        for row in ys.start >> log2..ys.end.div_ceil(1 << log2) {
            for rs in row * wide..(row + 1) * wide {
                let sao = pic.sao.get(rs).copied().unwrap_or_default();
                if sao.kind == [0; 3] {
                    continue;
                }
                let crossing = self.crossing(pic, rs);
                for c in 0..3 {
                    let sub = usize::from(c > 0);
                    let Some(b) = self.block(rs, c, ys.start >> sub..ys.end >> sub) else {
                        continue;
                    };
                    self.offset(pic, &b, &sao, crossing);
                    if exempt {
                        restore(pic, &b);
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

    /// Offsets `b`'s samples, copied to the finished picture before, as `sao` says; `crossing`
    /// tells which coding tree blocks around its own edge offsets may read.
    fn offset(&self, pic: &mut Current, b: &Block, sao: &Sao, crossing: [[bool; 3]; 3]) {
        let (Some(src), Some(out)) = (pic.planes.get(b.c), pic.out.get_mut(b.c)) else {
            return;
        };
        let (Some(&kind), Some(&band), Some(&class), Some(&offsets)) = (
            sao.kind.get(b.c),
            sao.band.get(b.c),
            sao.class.get(b.c),
            sao.offsets.get(b.c),
        ) else {
            return;
        };
        let (at, to, stride) = (src.at(b.x, b.from), out.at(b.x, b.from), src.width);
        let depth = pic.bit_depth;
        match (kind, &src.samples, &mut out.samples) {
            (0, ..) => {}
            (1, Samples::Bytes(s), Samples::Bytes(d)) => {
                band_offset(s, at, d, to, stride, b, (band, offsets), depth);
            }
            (1, Samples::Words(s), Samples::Words(d)) => {
                band_offset(s, at, d, to, stride, b, (band, offsets), depth);
            }
            (_, Samples::Bytes(s), Samples::Bytes(d)) => {
                edge_offset(s, at, d, to, stride, b, (class, offsets), (crossing, depth));
            }
            (_, Samples::Words(s), Samples::Words(d)) => {
                edge_offset(s, at, d, to, stride, b, (class, offsets), (crossing, depth));
            }
            _ => {}
        }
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
    let shift = bit_depth - 5;
    let most = (1i16 << bit_depth) - 1;
    let [o0, o1, o2, o3] = offsets;
    let rows = lines_mut(out, to, stride, b.w).zip(lines(src, at, stride, b.w));
    for (out, src) in rows.take(b.to - b.from) {
        for (o, &s) in out.iter_mut().zip(src) {
            let v = s.short();
            // How many bands past the first offset's, the last band followed by the first.
            let band = ((v >> shift) - i16::from(position)) & 31;
            // A pick of each offset by a mask, which the compiler turns into vectors.
            let pick = |of: i16, offset: i16| offset & -i16::from(band == of);
            let offset = pick(0, o0) | pick(1, o1) | pick(2, o2) | pick(3, o3);
            *o = S::from_short((v + offset).clamp(0, most));
        }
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
    for line in 0..count {
        // Whether each neighbour of the first column, of those between, and of the last may be
        // read: a neighbour above or below the block, or beside it, is another block's.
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
        let away = |[dx, dy]: [i32; 2]| dy as isize * stride as isize + dx as isize;
        // Columns that may be offset, in runs: the first alone, those between, the last alone.
        let runs = [0..1, 1..b.w - 1, b.w - 1..b.w];
        for (run, _) in runs.into_iter().zip(may).filter(|(_, may)| *may) {
            let first = at + line * stride + run.start;
            let get = |away: isize| {
                let from = first.checked_add_signed(away)?;
                src.get(from..from + run.len())
            };
            let o = to + line * stride;
            let (Some(s), Some(n0), Some(n1), Some(o)) = (
                get(0),
                get(away(sides[0])),
                get(away(sides[1])),
                out.get_mut(o + run.start..o + run.end),
            ) else {
                continue;
            };
            edge_line(s, n0, n1, o, offsets, most);
        }
    }
}

/// [`edge_offset`] for samples `s` whose neighbours are `n0` and `n1`.
#[inline(always)]
fn edge_line<S: Sample>(
    s: &[S],
    n0: &[S],
    n1: &[S],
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
fn restore(pic: &mut Current, b: &Block) {
    let sub = usize::from(b.c > 0);
    let unit = 4 >> sub;
    let (Some(src), Some(out)) = (pic.planes.get(b.c), pic.out.get_mut(b.c)) else {
        return;
    };
    for y in b.from..b.to {
        for x in (b.x..b.x + b.w).step_by(unit) {
            if pic.cells.get(x / unit, y / unit).has(Cell::UNFILTERED) {
                out.samples
                    .copy(out.at(x, y), &src.samples, src.at(x, y), unit);
            }
        }
    }
}

#[cfg(test)]
mod tests;
