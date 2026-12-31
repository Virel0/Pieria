//! The constrained directional enhancement filter, CDEF (7.15): the decoder's deringing of each
//! 8 × 8 block along the direction found in its luma samples, which the encoder runs on its
//! deblocked reconstruction so that later frames predict from what a decoder holds, and the
//! choice of each frame's strengths and of the strength each 64 × 64 block uses.

mod bands;
pub(crate) mod choose;
mod gather;
mod inside;
pub(crate) use inside::taps;

pub(crate) use bands::{filter_band, filter_on};
#[cfg(test)]
pub(crate) use choose::choose;
pub(crate) use choose::{choose_on, set_for};

use crate::deblock::Area;
use crate::frame::Grid;
use crate::plane::Plane;
use crate::tables::{CDEF_DIRECTIONS, CDEF_DIV_TABLE, CDEF_PRI_TAPS, CDEF_SEC_TAPS, CDEF_UV_DIR};

/// A primary and a secondary strength: `cdef_y_pri_strength` (0 to 15) and
/// `cdef_y_sec_strength` as the semantics use it (0, 1, 2 or 4), or the chroma ones.
pub(crate) type Strength = (u8, u8);

/// `cdef_params( )` as a frame codes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cdef {
    /// `CdefDamping`, 3 to 6.
    pub(crate) damping: u8,
    /// `cdef_bits`, 0 to 3: there are `1 << bits` sets of strengths.
    pub(crate) bits: u8,
    /// Each set's luma strengths.
    pub(crate) y: [Strength; 8],
    /// Each set's chroma strengths.
    pub(crate) uv: [Strength; 8],
}

impl Default for Cdef {
    /// No filtering: one set, of strengths 0.
    fn default() -> Self {
        Self {
            damping: 3,
            bits: 0,
            y: [(0, 0); 8],
            uv: [(0, 0); 8],
        }
    }
}

/// The `cdef_idx` of each 64 × 64 block of a frame, by rows: the set of strengths it uses,
/// or none (-1) where every block in it is skipped, so that none is coded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choices {
    /// 64 × 64 blocks across.
    pub(crate) cols: usize,
    /// The sets, -1 for none.
    pub(crate) idx: Vec<i8>,
}

impl Choices {
    /// `cdef_idx` of the 64 × 64 block holding the 4 × 4 block `r`, `c`.
    pub(crate) fn at(&self, r: usize, c: usize) -> i8 {
        self.idx
            .get((r / 16) * self.cols + c / 16)
            .copied()
            .unwrap_or(-1)
    }
}

/// Whether the 8 × 8 block at 4 × 4 block `r`, `c` is skipped whole: CDEF leaves it as it is.
pub(crate) fn skipped(grid: &Grid, r: usize, c: usize) -> bool {
    grid.skip(r, c) && grid.skip(r + 1, c) && grid.skip(r, c + 1) && grid.skip(r + 1, c + 1)
}

/// The CDEF process (7.15) on the deblocked `planes` (`CurrFrame`), giving `CdefFrame`, block
/// by block in order: what the tests hold [`filter_on`] to.
#[cfg(test)]
pub(crate) fn apply(
    planes: &[Plane; 3],
    grid: &Grid,
    area: Area,
    cdef: &Cdef,
    choices: &Choices,
) -> [Plane; 3] {
    let mut out = planes.clone();
    for r in (0..area.mi_rows).step_by(2) {
        for c in (0..area.mi_cols).step_by(2) {
            let Ok(idx) = usize::try_from(choices.at(r, c)) else {
                continue;
            };
            if skipped(grid, r, c) {
                continue;
            }
            let y = cdef.y.get(idx).copied().unwrap_or((0, 0));
            let uv = cdef.uv.get(idx).copied().unwrap_or((0, 0));
            let [py, pu, pv] = planes;
            let [oy, ou, ov] = &mut out;
            let Block { dir, var } = direction(py, c * 4, r * 4, area.bit_depth);
            let b = At { r, c, area };
            let luma = luma_strengths(y, dir, var, cdef.damping, area.bit_depth);
            filter(py, oy, 0, b, luma);
            let chroma = chroma_strengths(uv, dir, cdef.damping, area.bit_depth);
            filter(pu, ou, 1, b, chroma);
            filter(pv, ov, 2, b, chroma);
        }
    }
    out
}

/// What the direction process finds of an 8 × 8 block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Block {
    /// `yDir`, 0 to 7.
    pub(crate) dir: usize,
    /// `var`.
    pub(crate) var: i32,
}

/// The strengths, direction and damping one plane of a block filters with (7.15.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Filter {
    /// `priStr`, scaled to the bit depth.
    pub(crate) pri: i32,
    /// `secStr`, scaled to the bit depth.
    pub(crate) sec: i32,
    /// `dir`.
    pub(crate) dir: usize,
    /// `damping`.
    pub(crate) damping: i32,
    /// `coeffShift`, `BitDepth - 8`.
    pub(crate) shift: u32,
}

/// The luma filter of a block whose luma direction is `dir` and variance `var`, as 7.15.1
/// derives it: the primary strength scaled by the variance, and no direction without one.
pub(crate) fn luma_strengths(
    s: Strength,
    dir: usize,
    var: i32,
    damping: u8,
    bit_depth: u8,
) -> Filter {
    let shift = u32::from(bit_depth) - 8;
    let pri = i32::from(s.0) << shift;
    let dir = if pri == 0 { 0 } else { dir };
    let var_str = if var >> 6 != 0 {
        floor_log2(var >> 6).min(12)
    } else {
        0
    };
    let pri = if var != 0 {
        (pri * (4 + var_str) + 8) >> 4
    } else {
        0
    };
    Filter {
        pri,
        sec: i32::from(s.1) << shift,
        dir,
        damping: i32::from(damping) + shift as i32,
        shift,
    }
}

/// The chroma filter of a block whose luma direction is `dir`, as 7.15.1 derives it for 4:2:0:
/// the direction through `Cdef_Uv_Dir`, and one less damping.
pub(crate) fn chroma_strengths(s: Strength, dir: usize, damping: u8, bit_depth: u8) -> Filter {
    let shift = u32::from(bit_depth) - 8;
    let pri = i32::from(s.0) << shift;
    let dir = if pri == 0 {
        0
    } else {
        // Cdef_Uv_Dir[ 1 ][ 1 ][ yDir ].
        usize::from(CDEF_UV_DIR.get(24 + dir).copied().unwrap_or(0))
    };
    Filter {
        pri,
        sec: i32::from(s.1) << shift,
        dir,
        damping: i32::from(damping) + shift as i32 - 1,
        shift,
    }
}

/// `FloorLog2( x )` of a positive `x`.
pub(crate) fn floor_log2(x: i32) -> i32 {
    31 - x.leading_zeros() as i32
}

/// Adds `values` to those of `sums` from `at` on.
#[inline(always)]
fn add_from<const N: usize>(sums: &mut [i16; 16], at: usize, values: [i16; N]) {
    if let Some(into) = sums.get_mut(at..at + N) {
        for (sum, v) in into.iter_mut().zip(values) {
            *sum += v;
        }
    }
}

/// The CDEF direction process (7.15.2) for the 8 × 8 luma block whose top left is `x0`, `y0`.
/// A row of the block is added to each direction's sums at once, at the place the row and
/// the direction give its first sample: a sum takes at most 8 samples of 8 bits.
pub(crate) fn direction(p: &Plane, x0: usize, y0: usize, bit_depth: u8) -> Block {
    direction_of(|i| {
        let mut x = [0i16; 8];
        for (x, &s) in x.iter_mut().zip(p.row(x0, y0 + i, 8)) {
            *x = ((s >> (bit_depth - 8)) as i16) - 128;
        }
        x
    })
}

/// [`direction`] for the block whose row `i` is `row(i)`: each sample at 8 bits, less 128.
#[inline(always)]
pub(crate) fn direction_of(row: impl Fn(usize) -> [i16; 8]) -> Block {
    let mut partial = [[0i16; 16]; 8];
    let [d0, d1, d2, d3, d4, d5, d6, d7] = &mut partial;
    for i in 0..8 {
        let x = row(i);
        let [a, b, c, d, e, f, g, h] = x;
        let pairs = [a + b, c + d, e + f, g + h];
        add_from(d0, i, x);
        add_from(d1, i, pairs);
        add_from(d2, i, [pairs.iter().sum::<i16>()]);
        add_from(d3, i, [g + h, e + f, c + d, a + b]);
        add_from(d4, i, [h, g, f, e, d, c, b, a]);
        add_from(d5, 3 - i / 2, x);
        add_from(d6, 0, x);
        add_from(d7, i / 2, x);
    }
    // Each direction's squared sums, each over the number of samples it adds up, times 840.
    // The numbers of a direction add up to 64 and a sample is at most 128 either way, so
    // a cost is at most 840 · 64 · 128² = 880,803,840.
    let mut cost = [0i32; 8];
    for (cost, (sums, over)) in cost.iter_mut().zip(partial.iter().zip(&COST_OVER)) {
        for (&v, &over) in sums.iter().zip(over) {
            *cost += i32::from(v) * i32::from(v) * over;
        }
    }
    let (mut best_cost, mut dir) = (0, 0);
    for (i, &c) in cost.iter().enumerate() {
        if c > best_cost {
            best_cost = c;
            dir = i;
        }
    }
    let opposite = cost.get((dir + 4) & 7).copied().unwrap_or(0);
    Block {
        dir,
        var: (best_cost - opposite) >> 10,
    }
}

/// What the square of each direction's sums counts for in its cost: 840 over how many
/// samples of the block the sum adds up, `Div_Table` of that number; nothing for a sum the
/// direction doesn't have.
#[expect(
    clippy::indexing_slicing,
    reason = "worked out while compiling, which an index past the end would stop"
)]
const COST_OVER: [[i32; 16]; 8] = {
    let mut over = [[0; 16]; 8];
    let mut d = 0;
    while d < 8 {
        let mut k = 0;
        while k < 16 {
            // How many samples lie on line `k` of direction `d`.
            let on = match d {
                2 | 6 if k < 8 => 8,
                0 | 4 if k < 8 => k + 1,
                0 | 4 if k < 15 => 15 - k,
                1 | 3 | 5 | 7 if k < 3 => 2 * k + 2,
                1 | 3 | 5 | 7 if k < 8 => 8,
                1 | 3 | 5 | 7 if k < 11 => 2 * (10 - k) + 2,
                _ => 0,
            };
            over[d][k] = CDEF_DIV_TABLE[on];
            k += 1;
        }
        d += 1;
    }
    over
};

/// Where an 8 × 8 block lies: its top left 4 × 4 block in the luma plane, and the frame.
/// [`direction`] a sample at a time, as 7.15.2 lists it: what it is held to.
#[cfg(test)]
pub(crate) fn direction_plain(p: &Plane, x0: usize, y0: usize, bit_depth: u8) -> Block {
    let mut partial = [[0i32; 15]; 8];
    for i in 0..8 {
        for (j, &s) in p.row(x0, y0 + i, 8).iter().enumerate() {
            let x = (i32::from(s) >> (bit_depth - 8)) - 128;
            for (d, k) in [
                (0, i + j),
                (1, i + j / 2),
                (2, i),
                (3, 3 + i - j / 2),
                (4, 7 + i - j),
                (5, 3 - i / 2 + j),
                (6, j),
                (7, i / 2 + j),
            ] {
                partial[d][k] += x;
            }
        }
    }
    let div = |i: usize| i64::from(CDEF_DIV_TABLE[i]);
    let sq = |d: usize, k: usize| i64::from(partial[d][k]) * i64::from(partial[d][k]);
    let cost: [i64; 8] = std::array::from_fn(|d| match d {
        2 | 6 => (0..8).map(|i| sq(d, i)).sum::<i64>() * div(8),
        0 | 4 => {
            (0..7)
                .map(|i| (sq(d, i) + sq(d, 14 - i)) * div(i + 1))
                .sum::<i64>()
                + sq(d, 7) * div(8)
        }
        _ => {
            (0..5).map(|j| sq(d, 3 + j)).sum::<i64>() * div(8)
                + (0..3)
                    .map(|j| (sq(d, j) + sq(d, 10 - j)) * div(2 * j + 2))
                    .sum::<i64>()
        }
    });
    let (mut best_cost, mut dir) = (0, 0);
    for (i, &c) in cost.iter().enumerate() {
        if c > best_cost {
            (best_cost, dir) = (c, i);
        }
    }
    Block {
        dir,
        var: ((best_cost - cost[(dir + 4) & 7]) >> 10) as i32,
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct At {
    /// The 4 × 4 block row.
    pub(crate) r: usize,
    /// The 4 × 4 block column.
    pub(crate) c: usize,
    /// The frame.
    pub(crate) area: Area,
}

/// `constrain( diff, threshold, damping )` (7.15.3).
fn constrain(diff: i32, threshold: i32, damping: i32) -> i32 {
    if threshold == 0 {
        return 0;
    }
    let adjust = (damping - floor_log2(threshold)).max(0);
    let magnitude = (threshold - (diff.abs() >> adjust)).clamp(0, diff.abs());
    if diff < 0 { -magnitude } else { magnitude }
}

/// The CDEF filter process (7.15.3) for the block `b` of `plane`: reads `input`
/// (`CurrFrame`) and writes the filtered block into `out` (`CdefFrame`).
#[cfg(test)]
pub(crate) fn filter(input: &Plane, out: &mut Plane, plane: usize, b: At, f: Filter) {
    filter_with(input, plane, b, f, |x, y, v| out.set(x, y, v as u16));
}

/// The CDEF filter process (7.15.3) for the block `b` of `plane` of `input`, giving each
/// filtered sample's column, row and value to `put`.
pub(crate) fn filter_with(
    input: &Plane,
    plane: usize,
    b: At,
    f: Filter,
    mut put: impl FnMut(usize, usize, i32),
) {
    let sub = usize::from(plane > 0);
    let (x0, y0) = ((b.c * 4) >> sub, (b.r * 4) >> sub);
    let n = 8 >> sub;
    let taps = usize::from((f.pri >> f.shift) & 1 == 1) * 2;
    let pri_tap = |k: usize| CDEF_PRI_TAPS.get(taps + k).copied().unwrap_or(0);
    let sec_tap = |k: usize| CDEF_SEC_TAPS.get(taps + k).copied().unwrap_or(0);
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (x0 + j, y0 + i);
            let v = input.at(x, y);
            let (mut sum, mut max, mut min) = (0, v, v);
            for k in 0..2 {
                for sign in [-1, 1] {
                    for (dir, primary) in [
                        (f.dir, true),
                        ((f.dir + 6) & 7, false),
                        ((f.dir + 2) & 7, false),
                    ] {
                        let Some(s) = sample(input, plane, (x, y), dir, k, sign, b.area) else {
                            continue;
                        };
                        sum += if primary {
                            pri_tap(k) * constrain(s - v, f.pri, f.damping)
                        } else {
                            sec_tap(k) * constrain(s - v, f.sec, f.damping)
                        };
                        max = max.max(s);
                        min = min.min(s);
                    }
                }
            }
            let filtered = v + ((8 + sum - i32::from(sum < 0)) >> 4);
            put(x, y, filtered.clamp(min, max));
        }
    }
}

/// `cdef_get_at( )`: the sample `k + 1` steps along `dir` from `x`, `y` in the direction of
/// `sign`, if it lies inside the frame's 4 × 4 blocks (`is_inside_filter_region`).
fn sample(
    p: &Plane,
    plane: usize,
    (x, y): (usize, usize),
    dir: usize,
    k: usize,
    sign: isize,
    area: Area,
) -> Option<i32> {
    let offset = |i: usize| {
        isize::from(
            CDEF_DIRECTIONS
                .get(dir * 4 + k * 2 + i)
                .copied()
                .unwrap_or(0),
        )
    };
    let y = y as isize + sign * offset(0);
    let x = x as isize + sign * offset(1);
    let sub = usize::from(plane > 0);
    let (y, x) = (usize::try_from(y).ok()?, usize::try_from(x).ok()?);
    let inside = (y << sub) >> 2 < area.mi_rows && (x << sub) >> 2 < area.mi_cols;
    inside.then(|| p.at(x, y))
}

#[cfg(test)]
mod tests;
