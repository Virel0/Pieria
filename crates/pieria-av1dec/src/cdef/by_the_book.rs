//! CDEF as the specification lists it, from a copy of the whole frame, against the filter that
//! works in place a line of blocks after another: both must give the same samples.

use pieria_av1_tables::{CDEF_DIRECTIONS, CDEF_PRI_TAPS, CDEF_SEC_TAPS, CDEF_UV_DIR, DIV_TABLE};
use pieria_core::Limits;

use super::{Cdef, Strengths, direction, fall};
use crate::craft::test_frame_with;
use crate::frame::{FrameCtx, Mi};
use crate::picture::Picture;
use crate::plane::{Grid, Plane};
use crate::simd::cdef::constrained;
use crate::tools::Tools;
use crate::util::{at, floor_log2};

/// The CDEF direction process: `yDir` and `var` of the 8x8 luma block at (`x0`, `y0`).
fn direction_listed(luma: &Plane, x0: usize, y0: usize, depth: u32) -> (usize, i32) {
    let mut partial = [[0i32; 15]; 8];
    for i in 0..8usize {
        for (j, &s) in luma.row(x0, y0 + i, 8).iter().enumerate() {
            let x = i32::from(s >> (depth - 8)) - 128;
            let places = [
                i + j,
                i + j / 2,
                i,
                3 + i - j / 2,
                7 + i - j,
                3 - i / 2 + j,
                j,
                i / 2 + j,
            ];
            for (line, place) in partial.iter_mut().zip(places) {
                if let Some(slot) = line.get_mut(place) {
                    *slot += x;
                }
            }
        }
    }
    let div = |i: usize| i32::from(at(&DIV_TABLE, i));
    let square = |d: usize, i: usize| {
        let v = at(&at(&partial, d), i);
        v * v
    };
    let mut cost = [0i32; 8];
    for i in 0..8 {
        cost[2] += square(2, i);
        cost[6] += square(6, i);
    }
    cost[2] *= div(8);
    cost[6] *= div(8);
    for i in 0..7 {
        cost[0] += (square(0, i) + square(0, 14 - i)) * div(i + 1);
        cost[4] += (square(4, i) + square(4, 14 - i)) * div(i + 1);
    }
    cost[0] += square(0, 7) * div(8);
    cost[4] += square(4, 7) * div(8);
    for i in (1..8).step_by(2) {
        let mut c: i32 = (0..5).map(|j| square(i, 3 + j)).sum();
        c *= div(8);
        for j in 0..3 {
            c += (square(i, j) + square(i, 10 - j)) * div(2 * j + 2);
        }
        if let Some(slot) = cost.get_mut(i) {
            *slot = c;
        }
    }
    let (mut best, mut dir) = (0, 0);
    for (i, &c) in cost.iter().enumerate() {
        if c > best {
            (best, dir) = (c, i);
        }
    }
    (dir, (best - at(&cost, (dir + 4) & 7)) >> 10)
}

/// `constrain( diff, threshold, damping )`.
fn constrain_listed(diff: i32, threshold: i32, damping: i32) -> i32 {
    if threshold == 0 {
        return 0;
    }
    let adjust = (damping - floor_log2(threshold as u32) as i32).max(0);
    let magnitude = (threshold - (diff.abs() >> adjust.min(31))).clamp(0, diff.abs());
    if diff < 0 { -magnitude } else { magnitude }
}

/// `constrain( diff, threshold, damping )`, both ways.
pub(super) fn constrain(diff: i32, threshold: i32, damping: i32) -> i32 {
    let x = 1023;
    let shift = if threshold == 0 {
        0
    } else {
        fall(threshold, damping)
    };
    let kept = constrained((x + diff) as u16, x as u16, threshold as u16, shift);
    assert_eq!(i32::from(kept), constrain_listed(diff, threshold, damping));
    i32::from(kept)
}

/// The CDEF filter process for one plane of the 8x8 block at 4x4 block (`r`, `c`): reads
/// `from`, the frame before CDEF, and writes `to`.
fn filter_listed(
    f: &FrameCtx<'_>,
    from: &Plane,
    to: &mut Plane,
    plane: usize,
    at4: [usize; 2],
    s: Strengths,
) {
    let (sub_x, sub_y) = f.sub(plane);
    let shift = f.bit_depth - 8;
    let (x0, y0) = ((at4[1] * 4) >> sub_x, (at4[0] * 4) >> sub_y);
    let (w, h) = (8usize >> sub_x, 8usize >> sub_y);
    let parity = ((s.pri >> shift) & 1) as usize;
    // A sample `k` + 1 steps along direction `dir`, forwards or backwards, if it lies in the
    // frame.
    let fetch = |i: usize, j: usize, dir: usize, k: usize, sign: i32| -> Option<i32> {
        let step = CDEF_DIRECTIONS.get((dir * 2 + k) * 2..(dir * 2 + k) * 2 + 2)?;
        let y = (y0 + i) as i32 + sign * i32::from(at(step, 0));
        let x = (x0 + j) as i32 + sign * i32::from(at(step, 1));
        let inside = y >= 0
            && x >= 0
            && ((y as usize) << sub_y) >> 2 < f.mi_rows
            && ((x as usize) << sub_x) >> 2 < f.mi_cols;
        inside.then(|| i32::from(from.get(x as usize, y as usize)))
    };
    for i in 0..h {
        for j in 0..w {
            let x = i32::from(from.get(x0 + j, y0 + i));
            let (mut sum, mut max, mut min) = (0, x, x);
            for k in 0..2 {
                for sign in [-1, 1] {
                    if let Some(p) = fetch(i, j, s.dir, k, sign) {
                        let tap = i32::from(at(&CDEF_PRI_TAPS, parity * 2 + k));
                        sum += tap * constrain_listed(p - x, s.pri, s.damping);
                        (max, min) = (max.max(p), min.min(p));
                    }
                    for dir in [(s.dir + 6) & 7, (s.dir + 2) & 7] {
                        if let Some(p) = fetch(i, j, dir, k, sign) {
                            let tap = i32::from(at(&CDEF_SEC_TAPS, parity * 2 + k));
                            sum += tap * constrain_listed(p - x, s.sec, s.damping);
                            (max, min) = (max.max(p), min.min(p));
                        }
                    }
                }
            }
            let filtered = x + ((8 + sum - i32::from(sum < 0)) >> 4);
            to.set(x0 + j, y0 + i, filtered.clamp(min, max) as u16);
        }
    }
}

/// The CDEF block process for the 8x8 block at 4x4 block (`r`, `c`), whose 64x64 block read
/// `idx`.
fn block_listed(
    f: &FrameCtx<'_>,
    mi: &Grid<Mi>,
    from: &Picture,
    to: &mut Picture,
    at4: [usize; 2],
    idx: usize,
) {
    let [r, c] = at4;
    let skip = [(r, c), (r + 1, c), (r, c + 1), (r + 1, c + 1)]
        .iter()
        .all(|&(row, col)| mi.get(col, row).skip);
    if skip {
        return;
    }
    let cdef = &f.hdr.cdef;
    let shift = f.bit_depth - 8;
    let [luma, ..] = &from.planes;
    let (y_dir, var) = direction_listed(luma, c * 4, r * 4, f.bit_depth);
    let damping = i32::from(cdef.cdef_damping_minus_3) + 3 + shift as i32;
    let pri = i32::from(at(&cdef.cdef_y_pri_strength, idx)) << shift;
    let sec = i32::from(at(&cdef.cdef_y_sec_strength, idx)) << shift;
    let var_strength = if var >> 6 != 0 {
        floor_log2((var >> 6) as u32).min(12) as i32
    } else {
        0
    };
    let luma_strengths = Strengths {
        up: shift,
        pri: if var != 0 {
            (pri * (4 + var_strength) + 8) >> 4
        } else {
            0
        },
        sec,
        damping,
        dir: if pri == 0 { 0 } else { y_dir },
    };
    if let (Some(from), Some(to)) = (from.planes.first(), to.planes.first_mut()) {
        filter_listed(f, from, to, 0, at4, luma_strengths);
    }
    if f.num_planes == 1 {
        return;
    }
    let pri = i32::from(at(&cdef.cdef_uv_pri_strength, idx)) << shift;
    let chroma = Strengths {
        up: shift,
        pri,
        sec: i32::from(at(&cdef.cdef_uv_sec_strength, idx)) << shift,
        damping: damping - 1,
        dir: if pri == 0 {
            0
        } else {
            usize::from(at(&CDEF_UV_DIR, (f.sub_x * 2 + f.sub_y) * 8 + y_dir))
        },
    };
    for plane in 1..3 {
        if let (Some(from), Some(to)) = (from.planes.get(plane), to.planes.get_mut(plane)) {
            filter_listed(f, from, to, plane, at4, chroma);
        }
    }
}

/// The CDEF process: `to`, a copy of `from`, takes the filtered samples of every 8x8 block
/// whose 64x64 block read a `cdef_idx`.
fn cdef_listed(
    f: &FrameCtx<'_>,
    mi: &Grid<Mi>,
    cdef_idx: &Grid<i8>,
    from: &Picture,
    to: &mut Picture,
) {
    for r in (0..f.mi_rows).step_by(2) {
        for c in (0..f.mi_cols).step_by(2) {
            let idx = cdef_idx.get(c / 16, r / 16);
            if let Ok(idx) = usize::try_from(idx) {
                block_listed(f, mi, from, to, [r, c], idx);
            }
        }
    }
}

/// Pseudorandom numbers, the same on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn plane(&mut self, w: usize, h: usize, depth: u32) -> Plane {
        let mut plane = Plane::new(w, h, 0, &Limits::default()).unwrap();
        let (kind, max) = (self.below(3), (1 << depth) - 1);
        let (sx, sy) = (self.below(40), self.below(40));
        for y in 0..h {
            for x in 0..w {
                // Noise over the whole range, noise about a slope, or extremes.
                let v = match kind {
                    0 => self.below(max + 1),
                    1 => (x as u64 * sx + y as u64 * sy) / 8 + self.below(24),
                    _ => self.below(2) * max,
                };
                plane.set(x, y, v.min(max) as u16);
            }
        }
        plane
    }
}

/// Every difference of two samples, by every strength a frame may give and every damping.
#[test]
fn a_difference_is_held_back_as_listed() {
    for up in [0, 2] {
        for strength in (0..16).chain([1, 2, 4]) {
            for damping in 2 + up..=6 + up {
                for diff in -1023..=1023 {
                    constrain(diff, strength << up, damping);
                }
            }
        }
    }
}

#[test]
fn a_sample_outside_the_frame_adds_nothing() {
    for x in 0..1024 {
        for strength in [1, 15, 60] {
            for shift in 0..8 {
                assert_eq!(
                    constrained(crate::simd::cdef::ABSENT, x, strength, shift),
                    0
                );
            }
        }
    }
}

#[test]
fn a_direction_is_found_as_listed() {
    let mut random = Random(0x1234_5678_9abc_def1);
    for i in 0..600 {
        let depth = if i & 1 == 0 { 8 } else { 10 };
        let plane = random.plane(8, 8, depth);
        assert_eq!(
            direction(&plane, 0, 0, depth),
            direction_listed(&plane, 0, 0, depth)
        );
    }
}

/// Filters a frame of `cols` by `rows` 4x4 blocks both ways, its strengths and skipped blocks
/// random.
fn both_ways(random: &mut Random, [cols, rows]: [usize; 2], depth: u32) {
    let mut change = |hdr: &mut pieria_headers::av1::FrameHeader| {
        (hdr.size.mi_cols, hdr.size.mi_rows) = (cols as u32, rows as u32);
        hdr.cdef.cdef_damping_minus_3 = random.below(4) as u8;
        for i in 0..8 {
            // Often none, so that one of the two filters runs alone.
            let mut some = |most: u64| (random.below(3) as u8).min(1) * random.below(most) as u8;
            hdr.cdef.cdef_y_pri_strength[i] = some(16);
            hdr.cdef.cdef_uv_pri_strength[i] = some(16);
            hdr.cdef.cdef_y_sec_strength[i] = [0, 1, 2, 4][some(4) as usize];
            hdr.cdef.cdef_uv_sec_strength[i] = [0, 1, 2, 4][some(4) as usize];
        }
    };
    let mut header = pieria_headers::av1::FrameHeader::default();
    change(&mut header);
    let set = |hdr: &mut pieria_headers::av1::FrameHeader| {
        hdr.size.mi_cols = header.size.mi_cols;
        hdr.size.mi_rows = header.size.mi_rows;
        hdr.cdef = header.cdef;
    };
    test_frame_with(set, |f| {
        let limits = Limits::default();
        let mut f = *f;
        f.bit_depth = depth;
        let mut from = Picture::new(cols * 4, rows * 4, depth, false, &limits).unwrap();
        for plane in &mut from.planes {
            *plane = random.plane(plane.width, plane.height, depth);
        }
        let mut mi: Grid<Mi> = Grid::new(cols + 32, rows + 32, &limits).unwrap();
        let mut idx: Grid<i8> = Grid::new(cols / 16 + 2, rows / 16 + 2, &limits).unwrap();
        // Whole lines of blocks are skipped now and then.
        for y in (0..rows).step_by(2) {
            let most = random.below(4);
            for x in (0..cols).step_by(2) {
                let skip = random.below(4) >= most;
                mi.each(x, y, 2, 2, |m| m.skip = skip);
            }
        }
        let (across, down) = (idx.width, idx.height);
        for (x, y) in (0..across).flat_map(|x| (0..down).map(move |y| (x, y))) {
            let read = random.below(9) as i8 - 1;
            idx.each(x, y, 1, 1, |i| *i = read);
        }
        let mut want = from.clone();
        cdef_listed(&f, &mi, &idx, &from, &mut want);
        let mut got = from;
        let mut cdef = Cdef::new(&f, &limits).unwrap();
        for line in 0..rows / 2 {
            cdef.line(&f, &mi, &idx, &mut got, line, &mut Tools::default());
        }
        assert_eq!(got, want, "{cols} x {rows} at {depth} bits");
    });
}

#[test]
fn a_frame_filtered_in_place_is_the_one_the_specification_lists() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for _ in 0..12 {
        for depth in [8, 10] {
            for size in [[2, 2], [16, 16], [18, 6], [34, 20], [50, 34]] {
                both_ways(&mut random, size, depth);
            }
        }
    }
}
