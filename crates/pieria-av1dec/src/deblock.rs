//! The loop filter (7.14): the deblocking of a frame's transform block edges, the vertical
//! ones of the whole frame and then the horizontal ones, each with a filter as wide as the
//! blocks either side allow and as strong as their modes, segments and deltas say.

use crate::consts::{
    MAX_LOOP_FILTER, block_height, block_width, imode, refs, subsampled_size, tx_height, tx_width,
};
use crate::frame::{FrameCtx, Mi};
use crate::picture::Picture;
use crate::plane::{Grid, Plane};
use crate::tools::{Tool, Tools};
use crate::util::at;

/// `SEG_LVL_ALT_LF_Y_V`, the first of the four segment features that change a filter level.
const SEG_LVL_ALT_LF_Y_V: usize = 1;

/// The strength of the filter along one edge: `lvl`, `limit`, `blimit` and `thresh` (7.14.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    /// The adaptive filter strength process for a block.
    pub(crate) fn filter_strength(&self, mi: &Mi, plane: usize, pass: usize) -> Strength {
        let lvl = self.filter_level(mi, plane, pass);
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

/// The samples across an edge: `p6` to `p0` before it and `q0` to `q6` after, read and
/// written along a step of the plane's data.
struct Across<'a> {
    data: &'a mut [u16],
    /// Where `q0` lies, and how far apart the samples across the edge are.
    at: usize,
    step: usize,
}

impl Across<'_> {
    /// The sample `i` places after the edge; before it for a negative `i`.
    #[inline(always)]
    fn get(&self, i: i32) -> i32 {
        let place = self.at as i64 + i64::from(i) * self.step as i64;
        i32::from(at(self.data, place.max(0) as usize))
    }

    #[inline(always)]
    fn set(&mut self, i: i32, value: i32) {
        let place = self.at as i64 + i64::from(i) * self.step as i64;
        if let Some(s) = self.data.get_mut(place.max(0) as usize) {
            *s = value as u16;
        }
    }
}

/// What the filter mask process finds across an edge: `hevMask`, `filterMask`, `flatMask`
/// and `flatMask2`.
struct Masks {
    hev: bool,
    filter: bool,
    flat: bool,
    flat2: bool,
}

/// The filter mask process (7.14.6.2).
fn masks(a: &Across<'_>, s: &Strength, size: usize, chroma: bool, depth: u32) -> Masks {
    let up = depth - 8;
    let diff = |i: i32, j: i32| (a.get(i) - a.get(j)).abs();
    // p0 is at -1, p1 at -2 and so on; q0 at 0.
    let (p1p0, q1q0) = (diff(-2, -1), diff(1, 0));
    let hev = p1p0 > s.thresh << up || q1q0 > s.thresh << up;
    let filter_len = match (size, chroma) {
        (4, _) => 4,
        (_, true) => 6,
        (8, _) => 8,
        _ => 16,
    };
    let (limit, blimit) = (s.limit << up, s.blimit << up);
    let mut over = p1p0 > limit || q1q0 > limit || diff(-1, 0) * 2 + diff(-2, 1) / 2 > blimit;
    if filter_len >= 6 {
        over |= diff(-3, -2) > limit || diff(2, 1) > limit;
    }
    if filter_len >= 8 {
        over |= diff(-4, -3) > limit || diff(3, 2) > limit;
    }
    let one = 1 << up;
    let mut flat = false;
    if size >= 8 {
        let mut rough = p1p0 > one || q1q0 > one || diff(-3, -1) > one || diff(2, 0) > one;
        if filter_len >= 8 {
            rough |= diff(-4, -1) > one || diff(3, 0) > one;
        }
        flat = !rough;
    }
    let flat2 = size >= 16 && !(4..=6).any(|i| diff(-1 - i, -1) > one || diff(i, 0) > one);
    Masks {
        hev,
        filter: !over,
        flat,
        flat2,
    }
}

/// The narrow filter process (7.14.6.3).
fn narrow(a: &mut Across<'_>, hev: bool, depth: u32) {
    let offset = 0x80 << (depth - 8);
    let clamp = |v: i32| v.clamp(-(1 << (depth - 1)), (1 << (depth - 1)) - 1);
    let (ps1, ps0) = (a.get(-2) - offset, a.get(-1) - offset);
    let (qs0, qs1) = (a.get(0) - offset, a.get(1) - offset);
    let base = if hev { clamp(ps1 - qs1) } else { 0 };
    let filter = clamp(base + 3 * (qs0 - ps0));
    let filter1 = clamp(filter + 4) >> 3;
    let filter2 = clamp(filter + 3) >> 3;
    a.set(0, clamp(qs0 - filter1) + offset);
    a.set(-1, clamp(ps0 + filter2) + offset);
    if !hev {
        let filter = (filter1 + 1) >> 1;
        a.set(1, clamp(qs1 - filter) + offset);
        a.set(-2, clamp(ps1 + filter) + offset);
    }
}

/// The wide filter process (7.14.6.4).
fn wide(a: &mut Across<'_>, log2_size: u32, chroma: bool) {
    let n: i32 = match (log2_size, chroma) {
        (4, _) => 6,
        (_, false) => 3,
        _ => 2,
    };
    let n2 = i32::from(log2_size == 4 || chroma);
    let mut filtered = [0i32; 12];
    for (slot, i) in filtered.iter_mut().zip(-n..n) {
        let mut t = 0;
        for j in -n..=n {
            let p = (i + j).clamp(-(n + 1), n);
            let tap = if j.abs() <= n2 { 2 } else { 1 };
            t += a.get(p) * tap;
        }
        *slot = (t + (1 << (log2_size - 1))) >> log2_size;
    }
    for (&value, i) in filtered.iter().zip(-n..n) {
        a.set(i, value);
    }
}

/// The sample filtering process (7.14.6.1) across one place of an edge. Gives what was
/// used: 0 for nothing, else the samples the filter spans.
fn filter_samples(
    a: &mut Across<'_>,
    s: &Strength,
    size: usize,
    chroma: bool,
    depth: u32,
) -> usize {
    let m = masks(a, s, size, chroma, depth);
    if !m.filter {
        0
    } else if size == 4 || !m.flat {
        narrow(a, m.hev, depth);
        4
    } else if size == 8 || !m.flat2 {
        wide(a, 3, chroma);
        8
    } else {
        wide(a, 4, chroma);
        16
    }
}

/// The edge loop filter process (7.14.2) for the 4x4 block at (`row`, `col`) of the frame.
fn filter_edge(
    f: &FrameCtx<'_>,
    mi: &Grid<Mi>,
    plane_data: &mut Plane,
    plane: usize,
    pass: usize,
    at4: [usize; 2],
    tools: &mut Tools,
) {
    let (sub_x, sub_y) = f.sub(plane);
    let [row, col] = at4;
    let (x, y) = (col * 4, row * 4);
    let size = &f.hdr.size;
    let on_screen = x < size.frame_width as usize
        && y < size.frame_height as usize
        && !(pass == 0 && x == 0)
        && !(pass == 1 && y == 0);
    if !on_screen {
        return;
    }
    let (row, col) = (row | sub_y, col | sub_x);
    let (xp, yp) = (x >> sub_x, y >> sub_y);
    let (dx, dy) = if pass == 0 { (1, 0) } else { (0, 1) };
    let prev_row = row.saturating_sub(dy << sub_y);
    let prev_col = col.saturating_sub(dx << sub_x);
    let here = mi.get(col, row);
    let prev = mi.get(prev_col, prev_row);
    let tx_size = usize::from(at(&mi.get(col >> sub_x, row >> sub_y).lf_tx, plane));
    let prev_tx = usize::from(at(
        &mi.get(prev_col >> sub_x, prev_row >> sub_y).lf_tx,
        plane,
    ));
    let plane_size = subsampled_size(usize::from(here.size), sub_x, sub_y);
    let (block_edge, tx_edge, base) = if pass == 0 {
        (
            xp.is_multiple_of(block_width(plane_size)),
            xp.is_multiple_of(tx_width(tx_size)),
            tx_width(prev_tx).min(tx_width(tx_size)),
        )
    } else {
        (
            yp.is_multiple_of(block_height(plane_size)),
            yp.is_multiple_of(tx_height(tx_size)),
            tx_height(prev_tx).min(tx_height(tx_size)),
        )
    };
    let is_intra = here.ref_frame[0] <= refs::INTRA;
    if !(tx_edge && (block_edge || !here.skip || is_intra)) {
        return;
    }
    let filter_size = base.min(if plane == 0 { 16 } else { 8 });
    let mut strength = f.filter_strength(&here, plane, pass);
    if strength.lvl == 0 {
        strength = f.filter_strength(&prev, plane, pass);
    }
    if strength.lvl == 0 {
        return;
    }
    let width = plane_data.width;
    for i in 0..4 {
        let (sx, sy) = (xp + dy * i, yp + dx * i);
        if sx >= width || sy >= plane_data.height {
            continue;
        }
        let mut across = Across {
            data: &mut plane_data.data,
            at: sy * width + sx,
            step: if pass == 0 { 1 } else { width },
        };
        match filter_samples(&mut across, &strength, filter_size, plane > 0, f.bit_depth) {
            4 => tools.hit(Tool::DeblockNarrow),
            8 => tools.hit(Tool::DeblockWide8),
            16 => tools.hit(Tool::DeblockWide16),
            _ => {}
        }
    }
}

/// The loop filter process over a whole frame.
pub(crate) fn loop_filter(
    f: &FrameCtx<'_>,
    mi: &Grid<Mi>,
    picture: &mut Picture,
    tools: &mut Tools,
) {
    let levels = &f.hdr.loop_filter.loop_filter_level;
    for (plane, data) in picture.planes.iter_mut().enumerate().take(f.num_planes) {
        if plane > 0 && at(levels, 1 + plane) == 0 {
            continue;
        }
        let (sub_x, sub_y) = f.sub(plane);
        for pass in 0..2 {
            for row in (0..f.mi_rows).step_by(1 << sub_y) {
                for col in (0..f.mi_cols).step_by(1 << sub_x) {
                    filter_edge(f, mi, data, plane, pass, [row, col], tools);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
