//! The loop filter (7.14): the deblocking of a frame's transform block edges, the vertical
//! ones and then the horizontal ones, each with a filter as wide as the blocks either side
//! allow and as strong as their modes, segments and deltas say.

mod edges;
pub(crate) mod lines;

use std::ops::Range;

use crate::consts::{MAX_LOOP_FILTER, imode, refs};
use crate::frame::{FrameCtx, Mi};
use crate::picture::Picture;
use crate::plane::{Grid, Plane, Sample};
use crate::simd::deblock as simd;
use crate::tools::{Tool, Tools};
use crate::util::{at, put};
use edges::{Edge, Edges, Line};
#[cfg(test)]
use lines::filter;
use lines::{EDGE, Eight, Job, Limits, Lines, Used, filtered, reach};

/// `SEG_LVL_ALT_LF_Y_V`, the first of the four segment features that change a filter level.
const SEG_LVL_ALT_LF_Y_V: usize = 1;

/// The strength of the filter along one edge: `lvl`, `limit`, `blimit` and `thresh` (7.14.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Strength {
    pub(crate) lvl: i32,
    pub(crate) limit: i32,
    pub(crate) blimit: i32,
    pub(crate) thresh: i32,
}

/// The strengths of the filter levels.
type Strengths = [Strength; MAX_LOOP_FILTER as usize + 1];

impl FrameCtx<'_> {
    /// The adaptive filter strength selection process: `lvl` of a block, for the vertical and
    /// the horizontal edges of luma and for either plane of chroma.
    pub(crate) fn filter_levels(
        &self,
        delta_lf: [i8; 4],
        segment: usize,
        ref_frame: i8,
        y_mode: usize,
    ) -> [u8; 4] {
        let lf = &self.hdr.loop_filter;
        let mode_type = y_mode >= imode::NEARESTMV
            && y_mode != imode::GLOBALMV
            && y_mode != imode::GLOBAL_GLOBALMV;
        std::array::from_fn(|i| {
            let delta_lf = if self.hdr.delta_lf_multi {
                at(&delta_lf, i)
            } else {
                delta_lf[0]
            };
            let base = i32::from(delta_lf) + i32::from(at(&lf.loop_filter_level, i));
            let mut lvl = base.clamp(0, MAX_LOOP_FILTER);
            let feature = SEG_LVL_ALT_LF_Y_V + i;
            if self.seg_feature(segment, feature) {
                lvl = (lvl + self.seg_data(segment, feature)).clamp(0, MAX_LOOP_FILTER);
            }
            if lf.loop_filter_delta_enabled {
                let shift = lvl >> 5;
                let deltas = &lf.loop_filter_ref_deltas;
                lvl += i32::from(at(deltas, ref_frame.max(0) as usize)) << shift;
                if ref_frame > refs::INTRA {
                    let deltas = &lf.loop_filter_mode_deltas;
                    lvl += i32::from(at(deltas, usize::from(mode_type))) << shift;
                }
                lvl = lvl.clamp(0, MAX_LOOP_FILTER);
            }
            lvl as u8
        })
    }

    /// What the adaptive filter strength process makes of level `lvl`.
    fn filter_strength(&self, lvl: i32) -> Strength {
        let sharpness = i32::from(self.hdr.loop_filter.loop_filter_sharpness);
        let shift = match sharpness {
            5.. => 2,
            1..=4 => 1,
            _ => 0,
        };
        let limit = if sharpness > 0 {
            (lvl >> shift).clamp(1, 9 - sharpness)
        } else {
            (lvl >> shift).max(1)
        };
        Strength {
            lvl,
            limit,
            blimit: 2 * (lvl + 2) + limit,
            thresh: lvl >> 4,
        }
    }
}

/// Eight samples from `row`, those past its end 0.
#[inline(always)]
fn eight<T: Sample>(row: &[T]) -> [u16; 8] {
    if let Some(row) = row.first_chunk::<8>() {
        return row.map(Into::into);
    }
    let mut some = [0; 8];
    some.iter_mut().zip(row).for_each(|(to, &v)| *to = v.into());
    some
}

/// Writes `from` to `row`, as far as it goes.
#[inline(always)]
fn put_eight<T: Sample>(row: &mut [T], from: [u16; 8]) {
    if let Some(row) = row.first_chunk_mut::<8>() {
        *row = from.map(|v| T::narrow(v as i16));
    } else {
        row.iter_mut()
            .zip(from)
            .for_each(|(to, v)| *to = T::narrow(v as i16));
    }
}

/// The vertical edges of two lines of a plane's blocks, one above the other.
struct Vertical<'a, T: Copy> {
    lines: [Option<Line<'a>>; 2],
    to: &'a mut Plane<T>,
    tools: &'a mut Tools,
}

impl<T: Sample> Job for Vertical<'_, T> {
    #[inline(always)]
    fn run<V: Eight>(self, has: V::Has) {
        let Self { lines, to, tools } = self;
        let Some(first) = lines[0] else { return };
        let cols = first.edges.cols();
        // The next place of each line where an edge may be. The frame's own isn't filtered.
        let mut next = [1, if lines[1].is_some() { 1 } else { cols }];
        loop {
            let col = next[0].min(next[1]);
            if col >= cols {
                return;
            }
            let mut found = [None; 2];
            for ((line, next), found) in lines.iter().zip(&mut next).zip(&mut found) {
                if *next == col {
                    let edge = line.and_then(|line| line.edge(col));
                    let (edge, step) = edge.unwrap_or((None, cols));
                    (*found, *next) = (edge, col + step);
                }
            }
            let place = [col * 4, first.y];
            let [a, b] = found;
            let level = |edge: Option<Edge>| edge.map_or(0, |edge| edge.level);
            match (a, b) {
                (Some(a), Some(b)) if a.len != b.len => {
                    vertical::<V, T>(has, &first.edges, to, place, a.len, [a.level, 0], tools);
                    vertical::<V, T>(has, &first.edges, to, place, b.len, [0, b.level], tools);
                }
                (Some(edge), _) | (_, Some(edge)) => {
                    let levels = [level(a), level(b)];
                    vertical::<V, T>(has, &first.edges, to, place, edge.len, levels, tools);
                }
                _ => {}
            }
        }
    }
}

/// Filters the vertical edge at (`x`, `y`) of a plane on the eight rows from there, by filters
/// of up to `len` samples.
#[inline(always)]
fn vertical<V: Eight, T: Sample>(
    has: V::Has,
    edges: &Edges<'_>,
    to: &mut Plane<T>,
    place: [usize; 2],
    len: usize,
    levels: [usize; 2],
    tools: &mut Tools,
) {
    let limits = edges.limits::<V>(has, levels);
    let depth = edges.f.bit_depth;
    let used = match len {
        4 => across_rows::<V, T, 4>(to, place, &limits, depth),
        6 => across_rows::<V, T, 6>(to, place, &limits, depth),
        8 => across_rows::<V, T, 8>(to, place, &limits, depth),
        _ => across_rows::<V, T, 16>(to, place, &limits, depth),
    };
    count(used, tools);
}

/// [`vertical`] for one length.
#[inline(always)]
fn across_rows<V: Eight, T: Sample, const LEN: usize>(
    to: &mut Plane<T>,
    [x, y]: [usize; 2],
    limits: &Limits<V>,
    depth: u32,
) -> Used {
    let has = limits.limit.has();
    let mut lines: Lines<V> = [V::splat(has, 0); 14];
    let zero = [V::splat(has, 0); 8];
    // Four samples either side of the edge, or eight.
    let half = if LEN == 16 { 8 } else { 4 };
    let from = x.saturating_sub(half);
    let mut rows = [zero; 2];
    let [near, far] = &mut rows;
    for (i, row) in to.rows_mut(from, y, 2 * half, 8).enumerate() {
        put(near, i, V::load(has, &eight(row)));
        if LEN == 16 {
            put(
                far,
                i,
                V::load(has, &eight(row.get(8..).unwrap_or_default())),
            );
        }
    }
    let [near, far] = rows;
    let near = V::turned(near);
    if LEN == 16 {
        // `p7` and `q7` aren't read.
        let far = V::turned(far);
        let all = near.iter().skip(1).chain(far.iter().take(7));
        lines.iter_mut().zip(all).for_each(|(line, &v)| *line = v);
    } else {
        let inner = lines.iter_mut().skip(EDGE - 4);
        inner.zip(near).for_each(|(line, v)| *line = v);
    }
    let used = filtered::<V, LEN>(&mut lines, limits, depth);
    if used == [false; 3] {
        return used;
    }
    if LEN == 16 {
        let (p7, q7) = (near[0], V::turned(far)[7]);
        let [p6, p5, p4, p3, p2, p1, p0, q0, q1, q2, q3, q4, q5, q6] = lines;
        let near = V::turned([p7, p6, p5, p4, p3, p2, p1, p0]);
        let far = V::turned([q0, q1, q2, q3, q4, q5, q6, q7]);
        for (row, (near, far)) in to.rows_mut(from, y, 16, 8).zip(near.iter().zip(far)) {
            let (before, after) = row.split_at_mut(8.min(row.len()));
            put_eight(before, near.store());
            put_eight(after, far.store());
        }
    } else {
        let [_, _, _, p3, p2, p1, p0, q0, q1, q2, q3, ..] = lines;
        let near = V::turned([p3, p2, p1, p0, q0, q1, q2, q3]);
        for (row, near) in to.rows_mut(from, y, 8, 8).zip(near) {
            put_eight(row, near.store());
        }
    }
    used
}

/// The horizontal edges of a line of a plane's blocks.
struct Horizontal<'a, T: Copy> {
    line: Line<'a>,
    to: &'a mut Plane<T>,
    tools: &'a mut Tools,
}

impl<T: Sample> Job for Horizontal<'_, T> {
    #[inline(always)]
    fn run<V: Eight>(self, has: V::Has) {
        let Self { line, to, tools } = self;
        let cols = line.edges.cols();
        // Four places that wait for the four after them.
        let mut waiting: Option<(usize, Edge)> = None;
        let mut col = 0;
        while col < cols {
            let Some((edge, step)) = line.edge(col) else {
                break;
            };
            let end = cols.min(col + step);
            let Some(edge) = edge else {
                col = end;
                continue;
            };
            while col < end {
                match waiting.take() {
                    Some((at, first)) if at + 1 == col && first.len == edge.len => {
                        let levels = [first.level, edge.level];
                        horizontal::<V, T>(has, &line, to, at, edge.len, levels, tools);
                        col += 1;
                    }
                    other => {
                        if let Some((at, first)) = other {
                            let levels = [first.level, 0];
                            horizontal::<V, T>(has, &line, to, at, first.len, levels, tools);
                        }
                        if col + 2 <= end {
                            let levels = [edge.level; 2];
                            horizontal::<V, T>(has, &line, to, col, edge.len, levels, tools);
                            col += 2;
                        } else {
                            waiting = Some((col, edge));
                            col += 1;
                        }
                    }
                }
            }
        }
        if let Some((at, first)) = waiting {
            horizontal::<V, T>(has, &line, to, at, first.len, [first.level, 0], tools);
        }
    }
}

/// Filters the horizontal edge above the plane's 4x4 blocks `col` and `col + 1` of `line`, by
/// filters of up to `len` samples.
#[inline(always)]
fn horizontal<V: Eight, T: Sample>(
    has: V::Has,
    line: &Line<'_>,
    to: &mut Plane<T>,
    col: usize,
    len: usize,
    levels: [usize; 2],
    tools: &mut Tools,
) {
    let limits = line.edges.limits::<V>(has, levels);
    let (place, depth) = ([col * 4, line.y], line.edges.f.bit_depth);
    let used = match len {
        4 => across_columns::<V, T, 4>(to, place, &limits, depth),
        6 => across_columns::<V, T, 6>(to, place, &limits, depth),
        8 => across_columns::<V, T, 8>(to, place, &limits, depth),
        _ => across_columns::<V, T, 16>(to, place, &limits, depth),
    };
    count(used, tools);
}

/// [`horizontal`] for one length.
#[inline(always)]
fn across_columns<V: Eight, T: Sample, const LEN: usize>(
    to: &mut Plane<T>,
    [x, y]: [usize; 2],
    limits: &Limits<V>,
    depth: u32,
) -> Used {
    let has = limits.limit.has();
    let r = reach(LEN);
    let y = y.saturating_sub(r);
    let mut lines: Lines<V> = [V::splat(has, 0); 14];
    let inner = lines.iter_mut().skip(EDGE - r);
    for (line, row) in inner.zip(to.rows_mut(x, y, 8, 2 * r)) {
        *line = V::load(has, &eight(row));
    }
    let used = filtered::<V, LEN>(&mut lines, limits, depth);
    if used != [false; 3] {
        let inner = lines.iter().skip(EDGE - r);
        for (line, row) in inner.zip(to.rows_mut(x, y, 8, 2 * r)) {
            put_eight(row, line.store());
        }
    }
    used
}

/// Counts what was used at an edge.
#[inline(always)]
fn count([narrow, wide, widest]: Used, tools: &mut Tools) {
    tools.hit_if(narrow, Tool::DeblockNarrow);
    tools.hit_if(wide, Tool::DeblockWide8);
    tools.hit_if(widest, Tool::DeblockWide16);
}

/// The loop filter process over the rows `rows` of 4x4 blocks, those of one step of 64 luma
/// rows. The specification filters the vertical edges of the whole frame before the
/// horizontal ones; a step after another gives the same, since the horizontal edges of a step
/// reach no row of the next one.
pub(crate) fn loop_filter<T: Sample>(
    f: &FrameCtx<'_>,
    mi: &Grid<Mi>,
    picture: &mut Picture<T>,
    rows: Range<usize>,
    tools: &mut Tools,
) {
    let levels = &f.hdr.loop_filter.loop_filter_level;
    let mut strengths: Strengths = std::array::from_fn(|lvl| f.filter_strength(lvl as i32));
    // Places at level 0 aren't filtered: no difference is within limits below 0.
    strengths[0] = Strength {
        limit: -1,
        blimit: -1,
        ..Strength::default()
    };
    let strengths = &strengths;
    let unread = f.filter_levels([0; 4], 0, refs::INTRA, 0);
    for (plane, data) in picture.planes.iter_mut().enumerate().take(f.num_planes) {
        if plane > 0 && at(levels, 1 + plane) == 0 {
            continue;
        }
        let (_, sub_y) = f.sub(plane);
        for pass in 0..2 {
            let edges = Edges {
                f,
                mi,
                plane,
                pass,
                unread,
                strengths,
            };
            let lines = |row: usize| rows.contains(&row).then(|| edges.line(row)).flatten();
            let down = 1 << sub_y;
            for row in rows.clone().step_by(down * (2 - pass)) {
                let to = &mut *data;
                let tools = &mut *tools;
                if pass == 0 {
                    let lines = [lines(row), lines(row + down)];
                    simd::run(Vertical { lines, to, tools });
                } else if let Some(line) = lines(row) {
                    simd::run(Horizontal { line, to, tools });
                }
            }
        }
    }
}

#[cfg(test)]
use by_the_book::{Across, filter_samples, narrow, wide};

#[cfg(test)]
mod by_the_book;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod tests;
