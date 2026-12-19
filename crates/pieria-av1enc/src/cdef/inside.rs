//! The CDEF filter process (7.15.3) for a block whose neighbours all lie inside the frame,
//! as nearly every block's do: a row of the block at a time against the rows its neighbours
//! lie in, in plain arithmetic the compiler turns into vector instructions, with no test of
//! where a neighbour lies. It gives [`filter_with`]'s samples.
//!
//! Neighbours whose strength is zero are not read. They add nothing to the sum; they do count
//! among the samples the result is held between, but with one strength at zero that hold
//! never binds: the other's taps weigh 12 sixteenths together and `constrain` gives each
//! neighbour's difference or less, so the result already lies between the sample and those
//! neighbours.

use super::{At, CDEF_DIRECTIONS, CDEF_PRI_TAPS, CDEF_SEC_TAPS, Filter, floor_log2};
use crate::plane::{Plane, Samples};

/// A neighbour's place from a sample (rows down, columns right), its tap's weight, and its
/// strength.
type Tap = (isize, isize, i32, i32);

/// The neighbours `f` reads with a strength that isn't zero, and how many there are.
fn taps(f: Filter) -> ([Tap; 12], usize) {
    let set = usize::from((f.pri >> f.shift) & 1 == 1) * 2;
    let offset = |dir: usize, k: usize, i: usize| {
        isize::from(
            CDEF_DIRECTIONS
                .get(dir * 4 + k * 2 + i)
                .copied()
                .unwrap_or(0),
        )
    };
    let mut out = [(0, 0, 0, 0); 12];
    let mut count = 0;
    for k in 0..2 {
        let weights = [
            (f.dir, CDEF_PRI_TAPS.get(set + k), f.pri),
            ((f.dir + 6) & 7, CDEF_SEC_TAPS.get(set + k), f.sec),
            ((f.dir + 2) & 7, CDEF_SEC_TAPS.get(set + k), f.sec),
        ];
        for (dir, weight, strength) in weights {
            for sign in [-1, 1] {
                let weight = weight.copied().unwrap_or(0);
                let tap = (
                    sign * offset(dir, k, 0),
                    sign * offset(dir, k, 1),
                    weight,
                    strength,
                );
                if let (true, Some(slot)) = (strength != 0, out.get_mut(count)) {
                    *slot = tap;
                    count += 1;
                }
            }
        }
    }
    (out, count)
}

/// Filters the block `b` of `plane` of `input` with `f` into `out`, if every neighbour the
/// process could read lies inside the frame; otherwise does nothing and gives false.
pub(super) fn filter_inside(
    input: &Plane,
    out: &mut impl Samples,
    plane: usize,
    b: At,
    f: Filter,
) -> bool {
    let sub = usize::from(plane > 0);
    let (x0, y0) = ((b.c * 4) >> sub, (b.r * 4) >> sub);
    let n = 8 >> sub;
    let (w, h) = ((b.area.mi_cols * 4) >> sub, (b.area.mi_rows * 4) >> sub);
    // A neighbour lies at most 2 samples away, each way.
    if x0 < 2 || y0 < 2 || x0 + n + 2 > w || y0 + n + 2 > h {
        return false;
    }
    let (taps, count) = taps(f);
    let taps = taps.get(..count).unwrap_or(&[]);
    for y in y0..y0 + n {
        // In 16 bits: samples are 10 bits at most, a strength 60, and the weights 24 together.
        let mut v = [0i16; 8];
        for (v, &s) in v.iter_mut().zip(input.row(x0, y, n)) {
            *v = s as i16;
        }
        let (mut sum, mut min, mut max) = ([0i16; 8], v, v);
        for &(dy, dx, weight, strength) in taps {
            let row = input.row(x0.wrapping_add_signed(dx), y.wrapping_add_signed(dy), n);
            let adjust = (f.damping - floor_log2(strength)).max(0);
            let (weight, strength) = (weight as i16, strength as i16);
            let each = sum.iter_mut().zip(&mut min).zip(&mut max).zip(&v).zip(row);
            for ((((sum, min), max), &v), &s) in each {
                let s = s as i16;
                let diff = s - v;
                let magnitude = (strength - (diff.abs() >> adjust)).clamp(0, diff.abs());
                *sum += weight * if diff < 0 { -magnitude } else { magnitude };
                *min = (*min).min(s);
                *max = (*max).max(s);
            }
        }
        let each = v.iter().zip(&sum).zip(min.iter().zip(&max));
        for (d, ((&v, &sum), (&min, &max))) in out.row_mut(x0, y, n).iter_mut().zip(each) {
            let filtered = v + ((8 + sum - i16::from(sum < 0)) >> 4);
            *d = filtered.clamp(min, max) as u16;
        }
    }
    true
}
