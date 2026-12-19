//! The deblocking loop filter (7.14): the decoder's filtering across transform and block edges,
//! which the encoder runs on its reconstruction so that later frames predict from what a decoder
//! holds, and the choice of each frame's filter levels.
//!
//! Frames here code no segmentation, no loop filter deltas (`loop_filter_delta_enabled` 0) and
//! no delta loop filter levels, so every edge of a plane and direction is filtered at the
//! frame's level for it. Transform blocks are the size of their block (`TX_MODE_LARGEST`), at
//! most 64 × 64 for luma and 32 × 32 for chroma, and blocks are squares of 8 × 8 or more.

mod bands;
mod choose;
mod lines;

pub(crate) use bands::apply_on;
#[cfg(test)]
pub(crate) use choose::choose;
#[cfg(test)]
pub(crate) use choose::error;
pub(crate) use choose::{by_quantizer, choose_to};

use std::ops::Range;

use crate::frame::{Entry, FrameState, Grid};
use crate::plane::{Plane, Samples};

/// `MAX_LOOP_FILTER`.
pub(crate) const MAX_LEVEL: u8 = 63;

/// `loop_filter_params( )` as frames here code them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LoopFilter {
    /// `loop_filter_level[ i ]`: luma's vertical edges, luma's horizontal edges, Cb's, Cr's;
    /// each 0 to 63. The chroma levels are coded only when a luma level isn't 0.
    pub(crate) level: [u8; 4],
    /// `loop_filter_sharpness`, 0 to 7.
    pub(crate) sharpness: u8,
}

/// What the filter needs of a frame besides its samples: its size (`FrameWidth`,
/// `FrameHeight`, `MiCols`, `MiRows`) and `BitDepth`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Area {
    /// `FrameWidth`.
    pub(crate) width: usize,
    /// `FrameHeight`.
    pub(crate) height: usize,
    /// `MiCols`.
    pub(crate) mi_cols: usize,
    /// `MiRows`.
    pub(crate) mi_rows: usize,
    /// `BitDepth`.
    pub(crate) bit_depth: u8,
}

impl Area {
    /// The area of `frame`.
    pub(crate) fn of(frame: &FrameState) -> Self {
        Self {
            width: frame.width,
            height: frame.height,
            mi_cols: frame.mi_cols,
            mi_rows: frame.mi_rows,
            bit_depth: frame.bit_depth,
        }
    }
}

/// The loop filter process (7.14.1) on `planes`, whose blocks `grid` describes: nothing unless
/// a luma level is above 0, then each plane that filters, vertical edges before horizontal.
pub(crate) fn apply(planes: &mut [Plane; 3], grid: &Grid, area: Area, lf: LoopFilter) {
    if lf.level[0] == 0 && lf.level[1] == 0 {
        return;
    }
    for (plane, p) in planes.iter_mut().enumerate() {
        for pass in 0..2 {
            filter_plane(p, plane, pass, grid, area, lf);
        }
    }
}

/// The level that filters edges of `plane` in `pass` (`loop_filter_level[ i ]` with `i` as
/// 7.14.5 picks it).
fn level(lf: LoopFilter, plane: usize, pass: usize) -> u8 {
    let i = if plane == 0 { pass } else { plane + 1 };
    lf.level.get(i).copied().unwrap_or(0)
}

/// The strengths 7.14.4 derives from a level and the sharpness.
#[derive(Debug, Clone, Copy)]
struct Strength {
    limit: i32,
    blimit: i32,
    thresh: i32,
}

impl Strength {
    fn new(lvl: u8, sharpness: u8) -> Self {
        let lvl = i32::from(lvl);
        let sharpness = i32::from(sharpness);
        let shift = if sharpness > 4 {
            2
        } else if sharpness > 0 {
            1
        } else {
            0
        };
        let limit = if sharpness > 0 {
            (lvl >> shift).clamp(1, 9 - sharpness)
        } else {
            (lvl >> shift).max(1)
        };
        Self {
            limit,
            blimit: 2 * (lvl + 2) + limit,
            thresh: lvl >> 4,
        }
    }
}

/// `log2` of the side of a transform block of the block `e` in `plane`
/// (`LoopfilterTxSizes`): the block's own size, at most 64 for luma and 32 for chroma.
fn tx_log2(e: Entry, plane: usize) -> u32 {
    if plane == 0 {
        (u32::from(e.size) + 2).min(6)
    } else {
        (u32::from(e.size) + 1).clamp(2, 5)
    }
}

/// `log2` of the side of the block `e` in `plane` (`get_plane_residual_size`, 4:2:0).
fn block_log2(e: Entry, plane: usize) -> u32 {
    if plane == 0 {
        u32::from(e.size) + 2
    } else {
        (u32::from(e.size) + 1).max(2)
    }
}

/// The edge loop filter process (7.14.2) for every edge of `plane` in `pass` (0 for vertical
/// edges, 1 for horizontal ones), in the order of 7.14.1.
pub(crate) fn filter_plane(
    p: &mut impl Samples,
    plane: usize,
    pass: usize,
    grid: &Grid,
    area: Area,
    lf: LoopFilter,
) {
    filter_part(
        p,
        plane,
        pass,
        grid,
        area,
        lf,
        (0..area.mi_rows, 0..area.mi_cols),
    );
}

/// [`filter_plane`] for the edges at the 4 × 4 rows and columns of `part` alone, each range
/// starting at an even one.
fn filter_part(
    p: &mut impl Samples,
    plane: usize,
    pass: usize,
    grid: &Grid,
    area: Area,
    lf: LoopFilter,
    (rows, cols): (Range<usize>, Range<usize>),
) {
    if level(lf, plane, pass) == 0 {
        return;
    }
    let sub = usize::from(plane > 0);
    for row in rows.step_by(1 << sub) {
        let mut col = cols.start;
        while col < cols.end {
            col += filter_edge(p, plane, pass, (row, col), grid, area, lf);
        }
    }
}

/// The edge loop filter process (7.14.2) for the edge of `plane` in `pass` at 4 × 4 block
/// `row`, `col` of the luma plane, with its filter size (7.14.3). Gives how many 4 × 4 luma
/// columns further along the row the next place that can hold an edge lies: past the
/// transform block for vertical edges, which lie only at its left, and for horizontal ones
/// where this row is not its top.
fn filter_edge(
    p: &mut impl Samples,
    plane: usize,
    pass: usize,
    (row, col): (usize, usize),
    grid: &Grid,
    area: Area,
    lf: LoopFilter,
) -> usize {
    let sub = usize::from(plane > 0);
    let next = 1 << sub;
    let (x, y) = (col * 4, row * 4);
    let on_screen =
        x < area.width && y < area.height && !(pass == 0 && x == 0) && !(pass == 1 && y == 0);
    let lvl = level(lf, plane, pass);
    if !on_screen || lvl == 0 {
        return next;
    }
    let (dx, dy) = if pass == 0 { (1, 0) } else { (0, 1) };
    let (row, col) = (row | sub, col | sub);
    let (xp, yp) = (x >> sub, y >> sub);
    let here = grid.entry(row, col);
    let prev = grid.entry(row - (dy << sub), col - (dx << sub));
    let tx = tx_log2(here, plane);
    let along = if pass == 0 { xp } else { yp };
    let block_edge = along % (1 << block_log2(here, plane)) == 0;
    let tx_edge = along % (1 << tx) == 0;
    // The transform block's width in 4 × 4 luma columns, where this column is its first.
    let across = if xp % (1 << tx) == 0 {
        (((1usize << tx) >> 2) << sub).max(next)
    } else {
        next
    };
    if !tx_edge {
        return across;
    }
    let step = if pass == 0 { across } else { next };
    if !(block_edge || !here.skip || !here.inter) {
        return step;
    }
    let base = 1usize << tx.min(tx_log2(prev, plane));
    let size = base.min(if plane == 0 { 16 } else { 8 });
    let strength = Strength::new(lvl, lf.sharpness);
    let chroma = plane > 0;
    let reach = match size {
        4 => 2,
        8 if chroma => 3,
        8 => 4,
        _ => 7,
    };
    let at = lines::At {
        x: xp,
        y: yp,
        vertical: pass == 0,
        reach,
    };
    // The four lines at once where the plane holds them all, as it does but in a window cut
    // short of them.
    if let Some(mut four) = lines::gather(p, at) {
        let changed = lines::filter(&mut four, size, chroma, strength, area.bit_depth);
        lines::scatter(p, at, &four, changed.unsigned_abs());
        return step;
    }
    for i in 0..4 {
        let edge = Edge {
            x: xp + dy * i,
            y: yp + dx * i,
            across: (dx, dy),
            size,
            chroma: plane > 0,
        };
        filter_sample(p, edge, strength, area.bit_depth);
    }
    step
}

/// One line of samples across an edge.
#[derive(Debug, Clone, Copy)]
struct Edge {
    /// The first sample past the edge (`q0`).
    x: usize,
    /// See `x`.
    y: usize,
    /// The step across the edge, `(dx, dy)`.
    across: (usize, usize),
    /// `filterSize`: 4, 8 or 16.
    size: usize,
    /// Whether the plane is a chroma plane.
    chroma: bool,
}

/// Samples `p6` to `q6` across an edge: index `7 + k` holds the sample `k` steps past it, so
/// `p0` is at 6 and `q0` at 7.
type Taps = [i32; 14];

/// The sample `k` steps from the edge.
fn tap(s: &Taps, k: isize) -> i32 {
    s.get((k + 7) as usize).copied().unwrap_or(0)
}

/// The sample filtering process (7.14.6) at one sample of an edge.
fn filter_sample(p: &mut impl Samples, e: Edge, s: Strength, bit_depth: u8) {
    let reach: isize = match e.size {
        4 => 2,
        8 if e.chroma => 3,
        8 => 4,
        _ => 7,
    };
    let mut taps: Taps = [0; 14];
    let (dx, dy) = (e.across.0 as isize, e.across.1 as isize);
    for k in -reach..reach {
        let x = e.x as isize + k * dx;
        let y = e.y as isize + k * dy;
        if let (Ok(x), Ok(y), Some(t)) = (
            usize::try_from(x),
            usize::try_from(y),
            taps.get_mut((k + 7) as usize),
        ) {
            *t = p.at(x, y);
        }
    }
    let masks = masks(&taps, e, s, bit_depth);
    if !masks.filter {
        return;
    }
    let changed = if e.size == 4 || !masks.flat {
        narrow(&mut taps, masks.hev, bit_depth);
        -2..2
    } else if e.size == 8 || !masks.flat2 {
        let n = if e.chroma { 2 } else { 3 };
        wide(&mut taps, n, if e.chroma { 1 } else { 0 }, 3);
        -n..n
    } else {
        wide(&mut taps, 6, 1, 4);
        -6..6
    };
    for k in changed {
        let x = e.x as isize + k * dx;
        let y = e.y as isize + k * dy;
        if let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) {
            p.set(x, y, tap(&taps, k) as u16);
        }
    }
}

/// What the filter mask process (7.14.6.2) finds.
struct Masks {
    hev: bool,
    filter: bool,
    flat: bool,
    flat2: bool,
}

/// The filter mask process (7.14.6.2).
fn masks(s: &Taps, e: Edge, st: Strength, bit_depth: u8) -> Masks {
    let shift = u32::from(bit_depth) - 8;
    let q = |i: isize| tap(s, i);
    let p = |i: isize| tap(s, -1 - i);
    let thresh = st.thresh << shift;
    let hev = (p(1) - p(0)).abs() > thresh || (q(1) - q(0)).abs() > thresh;
    let filter_len = match e.size {
        4 => 4,
        _ if e.chroma => 6,
        8 => 8,
        _ => 16,
    };
    let (limit, blimit) = (st.limit << shift, st.blimit << shift);
    let mut mask = (p(1) - p(0)).abs() > limit
        || (q(1) - q(0)).abs() > limit
        || (p(0) - q(0)).abs() * 2 + (p(1) - q(1)).abs() / 2 > blimit;
    if filter_len >= 6 {
        mask |= (p(2) - p(1)).abs() > limit || (q(2) - q(1)).abs() > limit;
    }
    if filter_len >= 8 {
        mask |= (p(3) - p(2)).abs() > limit || (q(3) - q(2)).abs() > limit;
    }
    let one = 1 << shift;
    let flat_over = |range: std::ops::RangeInclusive<isize>| {
        range
            .into_iter()
            .any(|i| (p(i) - p(0)).abs() > one || (q(i) - q(0)).abs() > one)
    };
    let flat = e.size >= 8 && !flat_over(if filter_len >= 8 { 1..=3 } else { 1..=2 });
    let flat2 = e.size >= 16 && !flat_over(4..=6);
    Masks {
        hev,
        filter: !mask,
        flat,
        flat2,
    }
}

/// The narrow filter process (7.14.6.3).
fn narrow(s: &mut Taps, hev: bool, bit_depth: u8) {
    let half = 0x80 << (bit_depth - 8);
    let lo = -(1 << (bit_depth - 1));
    let hi = (1 << (bit_depth - 1)) - 1;
    let c = |v: i32| v.clamp(lo, hi);
    let ps1 = tap(s, -2) - half;
    let ps0 = tap(s, -1) - half;
    let qs0 = tap(s, 0) - half;
    let qs1 = tap(s, 1) - half;
    let filter = if hev { c(ps1 - qs1) } else { 0 };
    let filter = c(filter + 3 * (qs0 - ps0));
    let filter1 = c(filter + 4) >> 3;
    let filter2 = c(filter + 3) >> 3;
    let mut out = [
        (-1, c(ps0 + filter2)),
        (0, c(qs0 - filter1)),
        (0, 0),
        (0, 0),
    ];
    if !hev {
        let f = (filter1 + 1) >> 1;
        out[2] = (-2, c(ps1 + f));
        out[3] = (1, c(qs1 - f));
    }
    for (k, v) in out.into_iter().take(if hev { 2 } else { 4 }) {
        if let Some(t) = s.get_mut((k + 7) as usize) {
            *t = v + half;
        }
    }
}

/// The wide filter process (7.14.6.4) with `n` taps each side, `n2` of them doubled, and
/// `log2_size`.
fn wide(s: &mut Taps, n: isize, n2: isize, log2_size: u32) {
    let mut f = [0i32; 12];
    for (i, out) in (-n..n).zip(f.iter_mut()) {
        let mut t = 0;
        for j in -n..=n {
            let k = (i + j).clamp(-(n + 1), n);
            let weight = if j.abs() <= n2 { 2 } else { 1 };
            t += tap(s, k) * weight;
        }
        *out = (t + (1 << (log2_size - 1))) >> log2_size;
    }
    for (i, &v) in (-n..n).zip(f.iter()) {
        if let Some(t) = s.get_mut((i + 7) as usize) {
            *t = v;
        }
    }
}

#[cfg(test)]
mod tests;
