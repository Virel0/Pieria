//! The loop filter (7.14): the deblocking of a frame's transform block edges, the vertical
//! ones and then the horizontal ones, each with a filter as wide as the blocks either side
//! allow and as strong as their modes, segments and deltas say.

mod lines;

use std::ops::Range;

use crate::consts::{
    MAX_LOOP_FILTER, block_height, block_width, imode, refs, subsampled_size, tx_height, tx_width,
};
use crate::frame::{FrameCtx, Mi};
use crate::picture::Picture;
use crate::plane::{Grid, Plane, Sample};
use crate::tools::{Tool, Tools};
use crate::util::{at, put};
use lines::{EDGE, Lines, Used, filter, reach};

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

impl FrameCtx<'_> {
    /// The adaptive filter strength selection process: `lvl` for a block.
    fn filter_level(&self, mi: &Mi, plane: usize, pass: usize) -> i32 {
        let lf = &self.hdr.loop_filter;
        let i = if plane == 0 { pass } else { plane + 1 };
        let delta_lf = if self.hdr.delta_lf_multi {
            at(&mi.delta_lf, i)
        } else {
            mi.delta_lf[0]
        };
        let base = i32::from(delta_lf) + i32::from(at(&lf.loop_filter_level, i));
        let mut lvl = base.clamp(0, MAX_LOOP_FILTER);
        let segment = usize::from(mi.segment_id);
        let feature = SEG_LVL_ALT_LF_Y_V + i;
        if self.seg_feature(segment, feature) {
            lvl = (lvl + self.seg_data(segment, feature)).clamp(0, MAX_LOOP_FILTER);
        }
        if lf.loop_filter_delta_enabled {
            let shift = lvl >> 5;
            let reference = mi.ref_frame[0];
            let ref_delta = i32::from(at(&lf.loop_filter_ref_deltas, reference.max(0) as usize));
            lvl += ref_delta << shift;
            if reference > refs::INTRA {
                let mode = usize::from(mi.y_mode);
                let mode_type = mode >= imode::NEARESTMV
                    && mode != imode::GLOBALMV
                    && mode != imode::GLOBAL_GLOBALMV;
                lvl += i32::from(at(&lf.loop_filter_mode_deltas, usize::from(mode_type))) << shift;
            }
            lvl = lvl.clamp(0, MAX_LOOP_FILTER);
        }
        lvl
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

/// The samples across the vertical edge at (`x`, `y`) of a plane, on the four rows from
/// there, filtered by filters of up to `LEN` samples.
fn across_rows<T: Sample, const LEN: usize>(
    plane: &mut Plane<T>,
    [x, y]: [usize; 2],
    s: &Strength,
    depth: u32,
) -> Used {
    let r = reach(LEN);
    let mut lines: Lines = [[0; 4]; 14];
    for i in 0..4 {
        let row = plane.row(x.saturating_sub(r), y + i, 2 * r);
        for (line, &v) in lines.iter_mut().skip(EDGE - r).zip(row) {
            let v: u16 = v.into();
            put(line, i, v as i16);
        }
    }
    let used = filter::<LEN>(&mut lines, s, depth);
    if used != [false; 3] {
        for i in 0..4 {
            let row = plane.row_mut(x.saturating_sub(r), y + i, 2 * r);
            for (line, v) in lines.iter().skip(EDGE - r).zip(row) {
                *v = T::new(at(line, i).into());
            }
        }
    }
    used
}

/// As [`across_rows`] for the horizontal edge at (`x`, `y`), on the four columns from there.
fn across_columns<T: Sample, const LEN: usize>(
    plane: &mut Plane<T>,
    [x, y]: [usize; 2],
    s: &Strength,
    depth: u32,
) -> Used {
    let r = reach(LEN);
    let mut lines: Lines = [[0; 4]; 14];
    let inner = || (EDGE - r..EDGE + r).zip(y.saturating_sub(r)..);
    for (i, y) in inner() {
        if let (Some(line), Some(row)) = (lines.get_mut(i), plane.row(x, y, 4).first_chunk()) {
            *line = row.map(|v| Into::<u16>::into(v) as i16);
        }
    }
    let used = filter::<LEN>(&mut lines, s, depth);
    if used != [false; 3] {
        for (i, y) in inner() {
            let row = plane.row_mut(x, y, 4);
            row.iter_mut()
                .zip(at(&lines, i))
                .for_each(|(v, l)| *v = T::new(l.into()));
        }
    }
    used
}

/// The loop filter of one plane and one direction of its edges.
struct Edges<'a> {
    f: &'a FrameCtx<'a>,
    mi: &'a Grid<Mi>,
    plane: usize,
    /// 0 for the vertical edges, 1 for the horizontal ones.
    pass: usize,
    /// The strength of each level.
    strengths: &'a [Strength; MAX_LOOP_FILTER as usize + 1],
}

impl Edges<'_> {
    /// The edge loop filter process (7.14.2) for the plane's 4x4 blocks on row `row` of the
    /// frame's.
    fn row<T: Sample>(&self, to: &mut Plane<T>, row: usize, tools: &mut Tools) {
        let &Self { f, plane, pass, .. } = self;
        let (sub_x, sub_y) = f.sub(plane);
        let size = &f.hdr.size;
        if row * 4 >= size.frame_height as usize || (pass == 1 && row == 0) {
            return;
        }
        let y = (row * 4) >> sub_y;
        let row = row | sub_y;
        // The blocks either side of an edge, and the transform sizes over them.
        let up = if pass == 1 { 1 << sub_y } else { 0 };
        let (blocks, blocks_before) = (self.mi.row(row), self.mi.row(row - up));
        let sizes = self.mi.row(row >> sub_y << sub_y);
        let sizes_before = self.mi.row((row - up) >> sub_y << sub_y);
        let left = 1 - pass;
        let cols = f.mi_cols.min((size.frame_width as usize).div_ceil(4));
        for col in (left << sub_x..cols).step_by(1 << sub_x) {
            let (at4, col) = (col >> sub_x, col | sub_x);
            let (Some(here), Some(tx)) = (blocks.get(col), sizes.get(at4 << sub_x)) else {
                break;
            };
            let tx_size = usize::from(at(&tx.lf_tx, plane));
            // Where the edge lies across its direction.
            let (place, tx_length) = if pass == 0 {
                (at4 * 4, tx_width(tx_size))
            } else {
                (y, tx_height(tx_size))
            };
            if !place.is_multiple_of(tx_length) {
                continue;
            }
            // Inside an inter block without a residual only the block's own edges count.
            if here.skip && here.ref_frame[0] > refs::INTRA {
                let plane_size = subsampled_size(usize::from(here.size), sub_x, sub_y);
                let length = if pass == 0 {
                    block_width(plane_size)
                } else {
                    block_height(plane_size)
                };
                if !place.is_multiple_of(length) {
                    continue;
                }
            }
            let before = blocks_before.get(col - (left << sub_x));
            let tx_before = sizes_before.get((at4 - left) << sub_x);
            let (Some(before), Some(tx_before)) = (before, tx_before) else {
                continue;
            };
            let tx_before = usize::from(at(&tx_before.lf_tx, plane));
            let length = tx_length.min(if pass == 0 {
                tx_width(tx_before)
            } else {
                tx_height(tx_before)
            });
            let mut level = f.filter_level(here, plane, pass);
            if level == 0 {
                level = f.filter_level(before, plane, pass);
            }
            if level != 0 {
                let strength = at(self.strengths, level as usize);
                self.edge(to, [at4 * 4, y], length, &strength, tools);
            }
        }
    }

    /// Filters four places along the edge at (`x`, `y`) between transform blocks of which the
    /// shorter is `length` samples across the edge.
    fn edge<T: Sample>(
        &self,
        to: &mut Plane<T>,
        at: [usize; 2],
        length: usize,
        s: &Strength,
        tools: &mut Tools,
    ) {
        let depth = self.f.bit_depth;
        let [narrow, wide, widest] = match (self.pass, length, self.plane) {
            (0, 4, _) => across_rows::<T, 4>(to, at, s, depth),
            (0, _, 1..) => across_rows::<T, 6>(to, at, s, depth),
            (0, 8, _) => across_rows::<T, 8>(to, at, s, depth),
            (0, ..) => across_rows::<T, 16>(to, at, s, depth),
            (_, 4, _) => across_columns::<T, 4>(to, at, s, depth),
            (_, _, 1..) => across_columns::<T, 6>(to, at, s, depth),
            (_, 8, _) => across_columns::<T, 8>(to, at, s, depth),
            _ => across_columns::<T, 16>(to, at, s, depth),
        };
        tools.hit_if(narrow, Tool::DeblockNarrow);
        tools.hit_if(wide, Tool::DeblockWide8);
        tools.hit_if(widest, Tool::DeblockWide16);
    }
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
    let strengths = &std::array::from_fn(|lvl| f.filter_strength(lvl as i32));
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
                strengths,
            };
            for row in rows.clone().step_by(1 << sub_y) {
                edges.row(data, row, tools);
            }
        }
    }
}

#[cfg(test)]
use by_the_book::{Across, filter_samples, narrow, wide};

#[cfg(test)]
mod by_the_book;
#[cfg(test)]
mod tests;
