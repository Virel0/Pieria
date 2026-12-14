//! The neighbours the CDEF filter process (7.15.3) reads around each sample of a block,
//! gathered once for a direction, so that trying many strengths costs only the arithmetic. The
//! samples, whether each lies inside the frame, and the least and greatest of them don't
//! depend on the strengths; a neighbour outside counts as a difference of 0, which `constrain`
//! takes to 0, as skipping it does. The results are the filter's own.

use super::{At, CDEF_PRI_TAPS, CDEF_SEC_TAPS, Filter, constrain, sample};
use crate::plane::Plane;

/// One sample of the block and its neighbours' differences from it.
#[derive(Debug, Clone, Copy, Default)]
struct Taps {
    x: usize,
    y: usize,
    v: i32,
    /// Along the direction, `k` 0 then 1, each first against then along it.
    primary: [i32; 4],
    /// Along the direction 2 and 6 steps round, by `k`, each against then along it.
    secondary: [i32; 8],
    min: i32,
    max: i32,
}

/// A block's samples with their neighbours along one direction.
pub(super) struct Gathered {
    taps: Vec<Taps>,
}

/// Gathers the block `b` of `plane` of `input` along `dir`.
pub(super) fn gather(input: &Plane, plane: usize, b: At, dir: usize) -> Gathered {
    let sub = usize::from(plane > 0);
    let (x0, y0) = ((b.c * 4) >> sub, (b.r * 4) >> sub);
    let n = 8 >> sub;
    let mut taps = Vec::with_capacity(n * n);
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (x0 + j, y0 + i);
            let v = input.at(x, y);
            let mut t = Taps {
                x,
                y,
                v,
                min: v,
                max: v,
                ..Taps::default()
            };
            for k in 0..2 {
                for (s, sign) in [-1, 1].into_iter().enumerate() {
                    let near = [dir, (dir + 6) & 7, (dir + 2) & 7]
                        .map(|d| sample(input, plane, (x, y), d, k, sign, b.area));
                    for &s in near.iter().flatten() {
                        t.min = t.min.min(s);
                        t.max = t.max.max(s);
                    }
                    let diff = |s: Option<i32>| s.map_or(0, |s| s - v);
                    let [p, s6, s2] = near.map(diff);
                    if let Some(slot) = t.primary.get_mut(2 * k + s) {
                        *slot = p;
                    }
                    if let Some(slots) = t.secondary.get_mut(4 * k + 2 * s..4 * k + 2 * s + 2) {
                        slots.copy_from_slice(&[s6, s2]);
                    }
                }
            }
            taps.push(t);
        }
    }
    Gathered { taps }
}

/// The squared error against `source` of the gathered block filtered with `f` (whose
/// direction is the one gathered), over the visible `size` of the plane.
pub(super) fn error(g: &Gathered, source: &Plane, f: Filter, size: (usize, usize)) -> u64 {
    let taps = usize::from((f.pri >> f.shift) & 1 == 1) * 2;
    let pri_tap = |k: usize| CDEF_PRI_TAPS.get(taps + k).copied().unwrap_or(0);
    let sec_tap = |k: usize| CDEF_SEC_TAPS.get(taps + k).copied().unwrap_or(0);
    let mut total = 0u64;
    for t in &g.taps {
        if t.x >= size.0 || t.y >= size.1 {
            continue;
        }
        let mut sum = 0;
        for k in 0..2 {
            for s in 0..2 {
                let p = t.primary.get(2 * k + s).copied().unwrap_or(0);
                sum += pri_tap(k) * constrain(p, f.pri, f.damping);
                for &d in t
                    .secondary
                    .get(4 * k + 2 * s..4 * k + 2 * s + 2)
                    .unwrap_or(&[])
                {
                    sum += sec_tap(k) * constrain(d, f.sec, f.damping);
                }
            }
        }
        let filtered = (t.v + ((8 + sum - i32::from(sum < 0)) >> 4)).clamp(t.min, t.max);
        let d = i64::from(filtered) - i64::from(source.at(t.x, t.y));
        total += (d * d) as u64;
    }
    total
}
