//! Loop restoration as the specification lists it, a sample at a time with every position
//! clamped, and the filters under test run over a block of a plane beside it: both must give
//! the same samples.

use pieria_av1_tables::SGR_PARAMS;

use super::self_guided::{
    MTABLE_BITS, PRJ_BITS, RECIP_BITS, RST_BITS, SGR_BITS, self_guided_block,
};
use super::{FILTER_BITS, LrUnit, REACH, ROUND0, ROUND1, Work, wiener_block};
use crate::plane::Plane;
use crate::util::{at, clip1, round2};

/// What a block is restored from: the plane after CDEF and the plane before it, the plane's
/// last sample each way, and the stripe the block lies in.
pub(super) struct Source<'a> {
    pub(super) cdef: &'a Plane,
    pub(super) deblocked: &'a Plane,
    pub(super) end_x: i32,
    pub(super) end_y: i32,
    pub(super) stripe_start: i32,
    pub(super) stripe_end: i32,
}

impl Source<'_> {
    /// The get source sample process (7.17.6).
    pub(super) fn get(&self, x: i32, y: i32) -> i32 {
        let x = x.clamp(0, self.end_x) as usize;
        let y = y.clamp(0, self.end_y);
        let sample = if y < self.stripe_start {
            self.deblocked
                .get(x, y.max(self.stripe_start - 2).max(0) as usize)
        } else if y > self.stripe_end {
            self.deblocked.get(x, y.min(self.stripe_end + 2) as usize)
        } else {
            self.cdef.get(x, y as usize)
        };
        i32::from(sample)
    }
}

/// A block to restore: where it lies in its plane, and its size. Every sample of it lies
/// in one restoration unit and one stripe, and it starts on an even row.
#[derive(Debug, Clone, Copy)]
pub(super) struct Area {
    pub(super) x: usize,
    pub(super) y: usize,
    pub(super) w: usize,
    pub(super) h: usize,
}

/// What the listed filters work in.
#[derive(Debug, Default)]
struct Listed {
    /// The Wiener filter's rows after its horizontal pass.
    rows: Vec<i32>,
    /// `A` and `B` of the box filter, with one more sample all round the block.
    a: Vec<i32>,
    b: Vec<i32>,
    /// `flt0` and `flt1`.
    flt: [Vec<i32>; 2],
}

/// The Wiener filter process (7.17.4) with the Wiener coefficient process (7.17.5).
fn wiener_listed(
    src: &Source<'_>,
    unit: &LrUnit,
    area: Area,
    depth: u32,
    out: &mut Plane,
    work: &mut Listed,
) {
    let full = |coded: [i8; 3]| {
        let c = coded.map(i32::from);
        [
            c[0],
            c[1],
            c[2],
            128 - 2 * (c[0] + c[1] + c[2]),
            c[2],
            c[1],
            c[0],
        ]
    };
    let (vfilter, hfilter) = (full(unit.wiener[0]), full(unit.wiener[1]));
    let offset = 1 << (depth + FILTER_BITS - ROUND0 - 1);
    let limit = (1 << (depth + 1 + FILTER_BITS - ROUND0)) - 1;
    let (x, y) = (area.x as i32, area.y as i32);
    work.rows.clear();
    for r in 0..area.h + 6 {
        for c in 0..area.w {
            let s: i32 = hfilter
                .iter()
                .enumerate()
                .map(|(t, &tap)| tap * src.get(x + c as i32 + t as i32 - 3, y + r as i32 - 3))
                .sum();
            work.rows
                .push(round2(s, ROUND0).clamp(-offset, limit - offset));
        }
    }
    for r in 0..area.h {
        for c in 0..area.w {
            let s: i32 = vfilter
                .iter()
                .enumerate()
                .map(|(t, &tap)| tap * at(&work.rows, (r + t) * area.w + c))
                .sum();
            out.set(area.x + c, area.y + r, clip1(round2(s, ROUND1), depth));
        }
    }
}

/// `Round2( x, n )` for the box filter's wider sums.
fn round2_wide(x: i64, n: u32) -> i64 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

/// The box filter process (7.17.3) for one pass, into `work.flt[pass]`, a row of the block
/// after another. Gives whether the pass runs: its radius isn't 0.
fn box_filter(
    src: &Source<'_>,
    set: usize,
    pass: usize,
    area: Area,
    depth: u32,
    work: &mut Listed,
) -> bool {
    let r = i32::from(at(&SGR_PARAMS, set * 4 + pass * 2));
    if r == 0 {
        return false;
    }
    let eps = i64::from(at(&SGR_PARAMS, set * 4 + pass * 2 + 1));
    let n = i64::from((2 * r + 1) * (2 * r + 1));
    let n2e = n * n * eps;
    let s = ((1i64 << MTABLE_BITS) + n2e / 2) / n2e;
    let one_over_n = ((1i64 << RECIP_BITS) + n / 2) / n;
    let stride = area.w + 2;
    work.a.clear();
    work.b.clear();
    for i in 0..area.h + 2 {
        for j in 0..stride {
            let (mut a, mut b) = (0i64, 0i64);
            for dy in -r..=r {
                for dx in -r..=r {
                    let x = area.x as i32 + j as i32 - 1 + dx;
                    let c = i64::from(src.get(x, area.y as i32 + i as i32 - 1 + dy));
                    a += c * c;
                    b += c;
                }
            }
            let a = round2_wide(a, 2 * (depth - 8));
            let d = round2_wide(b, depth - 8);
            let p = (a * n - d * d).max(0);
            let z = round2_wide(p * s, MTABLE_BITS);
            let a2 = if z >= 255 {
                256
            } else if z == 0 {
                1
            } else {
                ((z << SGR_BITS) + z / 2) / (z + 1)
            };
            let b2 = ((1 << SGR_BITS) - a2) * b * one_over_n;
            work.a.push(a2 as i32);
            work.b.push(round2_wide(b2, RECIP_BITS) as i32);
        }
    }
    let Some(out) = work.flt.get_mut(pass) else {
        return false;
    };
    out.clear();
    for i in 0..area.h {
        let shift = if pass == 0 && i & 1 == 1 { 4 } else { 5 };
        for j in 0..area.w {
            let (mut a, mut b) = (0i64, 0i64);
            for dy in 0..3usize {
                for dx in 0..3usize {
                    // The first pass reads the rows above and below every other row only.
                    let weight = match (pass, (i + dy) & 1, dx == 1 || (pass == 1 && dy == 1)) {
                        (0, 1, _) => 0,
                        (0, _, true) => 6,
                        (0, _, false) => 5,
                        (_, _, true) => 4,
                        (_, _, false) => 3,
                    };
                    let place = (i + dy) * stride + j + dx;
                    a += weight * i64::from(at(&work.a, place));
                    b += weight * i64::from(at(&work.b, place));
                }
            }
            let v = a * i64::from(src.cdef.get(area.x + j, area.y + i)) + b;
            out.push(round2_wide(v, SGR_BITS + shift - RST_BITS) as i32);
        }
    }
    true
}

/// The self guided filter process (7.17.2).
fn self_guided_listed(
    src: &Source<'_>,
    unit: &LrUnit,
    area: Area,
    depth: u32,
    out: &mut Plane,
    work: &mut Listed,
) {
    let set = usize::from(unit.sgr_set);
    let ran = [
        box_filter(src, set, 0, area, depth, work),
        box_filter(src, set, 1, area, depth, work),
    ];
    let (w0, w1) = (i32::from(unit.sgr_xqd[0]), i32::from(unit.sgr_xqd[1]));
    let w2 = (1 << PRJ_BITS) - w0 - w1;
    let [flt0, flt1] = &work.flt;
    for i in 0..area.h {
        for j in 0..area.w {
            let u = i32::from(src.cdef.get(area.x + j, area.y + i)) << RST_BITS;
            let place = i * area.w + j;
            let mut v = w1 * u;
            v += w0 * if ran[0] { at(flt0, place) } else { u };
            v += w2 * if ran[1] { at(flt1, place) } else { u };
            out.set(
                area.x + j,
                area.y + i,
                clip1(round2(v, RST_BITS + PRJ_BITS), depth),
            );
        }
    }
}

/// Fills the window of `work` for the block `area`, a sample at a time.
fn fill(src: &Source<'_>, area: Area, work: &mut Work) {
    (work.w, work.h) = (area.w, area.h);
    let left = REACH as i32;
    for y in 0..area.h + 2 * REACH {
        for (x, s) in work.window_row(y).iter_mut().enumerate() {
            let (x, y) = (x as i32 - left, y as i32 - left);
            *s = src.get(area.x as i32 + x, area.y as i32 + y) as u16;
        }
    }
}

/// The Wiener filter of `unit` over `area`, both ways.
pub(super) fn wiener(
    src: &Source<'_>,
    unit: &LrUnit,
    area: Area,
    depth: u32,
    out: &mut Plane,
    work: &mut Work,
) {
    fill(src, area, work);
    let mut listed = out.clone();
    wiener_listed(src, unit, area, depth, &mut listed, &mut Listed::default());
    let rows = out.rows_mut(area.x, area.y, area.w, area.h);
    wiener_block(work, unit, depth, rows);
    assert_eq!(*out, listed, "{unit:?}");
}

/// The self guided filter of `unit` over `area`, both ways.
pub(super) fn self_guided(
    src: &Source<'_>,
    unit: &LrUnit,
    area: Area,
    depth: u32,
    out: &mut Plane,
    work: &mut Work,
) {
    fill(src, area, work);
    let mut listed = out.clone();
    self_guided_listed(src, unit, area, depth, &mut listed, &mut Listed::default());
    let rows = out.rows_mut(area.x, area.y, area.w, area.h);
    self_guided_block(work, unit, depth, rows);
    assert_eq!(*out, listed, "{unit:?}");
}
