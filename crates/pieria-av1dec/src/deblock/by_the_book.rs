//! The loop filter's sample filtering as the specification lists it, one place of an edge at a
//! time, beside the filters that take four at once: both must give the same samples.

use super::lines::{self, EDGE, Lines, reach};
use super::{Strength, filter};
use crate::util::at;

/// The samples across an edge: `p6` to `p0` before it and `q0` to `q6` after, read and
/// written along a step of the plane's data.
pub(super) struct Across<'a> {
    pub(super) data: &'a mut [u16],
    /// Where `q0` lies, and how far apart the samples across the edge are.
    pub(super) at: usize,
    pub(super) step: usize,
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
fn narrow_listed(a: &mut Across<'_>, hev: bool, depth: u32) {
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
fn wide_listed(a: &mut Across<'_>, log2_size: u32, chroma: bool) {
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
fn samples_listed(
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
        narrow_listed(a, m.hev, depth);
        4
    } else if size == 8 || !m.flat2 {
        wide_listed(a, 3, chroma);
        8
    } else {
        wide_listed(a, 4, chroma);
        16
    }
}

/// The samples across `a` as far as they are filtered, the same at all four places.
fn lines_of(a: &Across<'_>, reach: usize) -> Lines {
    let mut lines = [[0; 4]; 14];
    let from = EDGE - reach;
    for (i, line) in lines.iter_mut().enumerate().skip(from).take(2 * reach) {
        *line = [a.get(i as i32 - EDGE as i32) as i16; 4];
    }
    lines
}

/// Checks that `lines`, filtered, hold what `a` does.
fn same(a: &Across<'_>, lines: &Lines, reach: usize) {
    let got = lines.iter().enumerate().skip(EDGE - reach);
    for (i, line) in got.take(2 * reach) {
        assert_eq!([a.get(i as i32 - EDGE as i32) as i16; 4], *line, "line {i}");
    }
}

/// The narrow filter process, both ways.
pub(super) fn narrow(a: &mut Across<'_>, hev: bool, depth: u32) {
    let mut all = lines_of(a, 2);
    let hev_mask = [-i16::from(hev); 4];
    let four = [all[5], all[6], all[7], all[8]];
    all[5..9].copy_from_slice(&lines::narrow(four, hev_mask, depth));
    narrow_listed(a, hev, depth);
    same(a, &all, 2);
}

/// The wide filter process, both ways.
pub(super) fn wide(a: &mut Across<'_>, log2_size: u32, chroma: bool) {
    let len = match (log2_size, chroma) {
        (4, _) => 16,
        (_, false) => 8,
        _ => 6,
    };
    let mut all = lines_of(a, reach(len));
    let filtered = match len {
        16 => lines::wide::<6, 1>(&all, 4),
        8 => lines::wide::<3, 0>(&all, 3),
        _ => lines::wide::<2, 1>(&all, 3),
    };
    let n = reach(len) - 1;
    all[EDGE - n..EDGE + n].copy_from_slice(&filtered[..2 * n]);
    wide_listed(a, log2_size, chroma);
    same(a, &all, reach(len));
}

/// The filter of four places for a transform size and a kind of plane, and its length.
fn four(lines: &mut Lines, s: &Strength, size: usize, chroma: bool, depth: u32) -> [bool; 3] {
    match (size, chroma) {
        (4, _) => filter::<4>(lines, s, depth),
        (_, true) => filter::<6>(lines, s, depth),
        (8, _) => filter::<8>(lines, s, depth),
        _ => filter::<16>(lines, s, depth),
    }
}

/// How far the filter of a transform size and a kind of plane reads.
fn far_as(size: usize, chroma: bool) -> usize {
    reach(if chroma && size > 4 { 6 } else { size })
}

/// The sample filtering process across one place, both ways.
pub(super) fn filter_samples(
    a: &mut Across<'_>,
    s: &Strength,
    size: usize,
    chroma: bool,
    depth: u32,
) -> usize {
    let r = far_as(size, chroma);
    let mut lines = lines_of(a, r);
    let used = four(&mut lines, s, size, chroma, depth);
    let listed = samples_listed(a, s, size, chroma, depth);
    same(a, &lines, r);
    assert_eq!(used, [4, 8, 16].map(|len| len == listed));
    listed
}

#[test]
fn four_places_are_each_filtered_as_the_specification_lists() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n) as i32
    };
    let mut seen = [0; 17];
    for _ in 0..60_000 {
        let depth = if below(2) == 0 { 8 } else { 10 };
        let (size, chroma) =
            [(4, false), (8, false), (16, false), (4, true), (8, true)][below(5) as usize];
        let lvl = 1 + below(63);
        let limit = 1 + below(63);
        let s = Strength {
            lvl,
            limit,
            blimit: 2 * (lvl + 2) + limit,
            thresh: lvl >> 4,
        };
        // A step between two levels, and noise that is often within the flat threshold.
        let max = (1 << depth) - 1;
        let (level, step) = (below(max as u64 + 1), below(60) - 30);
        let mut samples = [[0u16; 14]; 4];
        let mut lines: Lines = [[0; 4]; 14];
        for (k, place) in samples.iter_mut().enumerate() {
            let noise = [1, 2, 3, 5, 12, 60, 1024][below(7) as usize];
            for (i, v) in place.iter_mut().enumerate() {
                let side = if i < EDGE { 0 } else { step };
                *v = (level + side + below(noise)).clamp(0, max) as u16;
                lines[i][k] = *v as i16;
            }
        }
        let used = four(&mut lines, &s, size, chroma, depth);
        let mut any = [false; 3];
        for (k, place) in samples.iter_mut().enumerate() {
            let mut a = Across {
                data: place,
                at: EDGE,
                step: 1,
            };
            let listed = samples_listed(&mut a, &s, size, chroma, depth);
            seen[listed] += 1;
            for (any, len) in any.iter_mut().zip([4, 8, 16]) {
                *any |= listed == len;
            }
            assert!(
                place
                    .iter()
                    .zip(&lines)
                    .all(|(&v, line)| v as i16 == line[k])
            );
        }
        assert_eq!(used, any);
    }
    // Every filter was used, and none, often.
    assert!(
        [0, 4, 8, 16].iter().all(|&len| seen[len] > 1000),
        "{seen:?}"
    );
}
