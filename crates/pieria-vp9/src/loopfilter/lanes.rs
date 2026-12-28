//! The sample filtering process (8.8.5) on eight lines across an edge at once: each value a
//! lane of eight numbers, one for each line, and each choice the specification makes for a
//! line a mask over the lanes, so that the compiler can turn the arithmetic into vector
//! instructions. [`super::lines`] words the same process a line at a time, and the tests
//! compare the two.

use super::lines::Strength;

/// How many lines are filtered at once.
pub(crate) const LINES: usize = 8;

/// One value for each line.
pub(crate) type Lane = [i32; LINES];

#[inline(always)]
fn zip(a: Lane, b: Lane, f: impl Fn(i32, i32) -> i32) -> Lane {
    let mut out = a;
    for (o, b) in out.iter_mut().zip(b) {
        *o = f(*o, b);
    }
    out
}

#[inline(always)]
fn map(a: Lane, f: impl Fn(i32) -> i32) -> Lane {
    a.map(f)
}

/// All ones where the two values differ by more than `limit`.
#[inline(always)]
fn apart(a: Lane, b: Lane, limit: i32) -> Lane {
    zip(a, b, |a, b| -i32::from((a - b).abs() > limit))
}

/// `a` where `mask` is set, `b` elsewhere.
#[inline(always)]
fn select(mask: Lane, a: Lane, b: Lane) -> Lane {
    let mut out = b;
    for ((o, a), m) in out.iter_mut().zip(a).zip(mask) {
        *o = (a & m) | (*o & !m);
    }
    out
}

/// The masks of the filter mask process (8.8.5.1): where to filter at all, where the edge
/// has high variance, and where four and eight samples each side are flat.
struct Masks {
    filter: Lane,
    hev: Lane,
    flat: Lane,
    flat2: Lane,
}

#[inline(always)]
fn masks(v: &[Lane; 16], size: u8, k: Strength) -> Masks {
    let shift = k.bit_depth - 8;
    let (limit, blimit, thresh) = (k.limit << shift, k.blimit << shift, k.thresh << shift);
    let one = 1 << shift;
    let or = |a: Lane, b: Lane| zip(a, b, |a, b| a | b);
    let [_, _, _, _, p3, p2, p1, p0, q0, q1, q2, q3, ..] = *v;
    let mut outside = or(apart(p3, p2, limit), apart(p2, p1, limit));
    outside = or(outside, or(apart(p1, p0, limit), apart(q1, q0, limit)));
    outside = or(outside, or(apart(q2, q1, limit), apart(q3, q2, limit)));
    let edge = zip(
        zip(p0, q0, |a, b| (a - b).abs() * 2),
        zip(p1, q1, |a, b| (a - b).abs() / 2),
        |a, b| a + b,
    );
    outside = or(outside, map(edge, |e| -i32::from(e > blimit)));
    let hev = or(apart(p1, p0, thresh), apart(q1, q0, thresh));
    let mut rough = [-1; LINES];
    if size >= 1 {
        rough = or(apart(p1, p0, one), apart(q1, q0, one));
        rough = or(rough, or(apart(p2, p0, one), apart(q2, q0, one)));
        rough = or(rough, or(apart(p3, p0, one), apart(q3, q0, one)));
    }
    let mut rough2 = [-1; LINES];
    if size >= 2 {
        rough2 = [0; LINES];
        for far in v.iter().take(4) {
            rough2 = or(rough2, apart(*far, p0, one));
        }
        for far in v.iter().skip(12) {
            rough2 = or(rough2, apart(*far, q0, one));
        }
    }
    Masks {
        filter: map(outside, |m| !m),
        hev,
        flat: map(rough, |m| !m),
        flat2: map(rough2, |m| !m),
    }
}

/// The narrow filter process (8.8.5.2): `p1`, `p0`, `q0` and `q1` filtered.
#[inline(always)]
fn narrow(v: &[Lane; 16], hev: Lane, bit_depth: u32) -> [Lane; 4] {
    let half = 1 << (bit_depth - 1);
    let bias = 0x80 << (bit_depth - 8);
    let clamp = move |x: i32| x.clamp(-half, half - 1);
    let signed = |a: Lane| map(a, |a| a - bias);
    let (ps1, ps0, qs0, qs1) = (signed(v[6]), signed(v[7]), signed(v[8]), signed(v[9]));
    let filter = zip(zip(ps1, qs1, |a, b| clamp(a - b)), hev, |f, m| f & m);
    let filter = zip(filter, zip(qs0, ps0, |a, b| 3 * (a - b)), |f, d| {
        clamp(f + d)
    });
    let filter1 = map(filter, |f| clamp(f + 4) >> 3);
    let filter2 = map(filter, |f| clamp(f + 3) >> 3);
    let oq0 = zip(qs0, filter1, |q, f| clamp(q - f) + bias);
    let op0 = zip(ps0, filter2, |p, f| clamp(p + f) + bias);
    let outer = map(filter1, |f| (f + 1) >> 1);
    let oq1 = select(hev, v[9], zip(qs1, outer, |q, f| clamp(q - f) + bias));
    let op1 = select(hev, v[6], zip(ps1, outer, |p, f| clamp(p + f) + bias));
    [op1, op0, oq0, oq1]
}

/// The wide filter process (8.8.5.3) with `N` samples each side of the middle one: the
/// `2 * N` samples around the edge filtered, from `p` of `N - 1`.
#[inline(always)]
fn wide<const N: usize>(v: &[Lane; 16], log2_size: u32) -> [Lane; 14] {
    let at = |k: isize| {
        let k = k.clamp(-(N as isize) - 1, N as isize);
        v.get((8 + k) as usize).copied().unwrap_or([0; LINES])
    };
    let add = |a: Lane, b: Lane| zip(a, b, |a, b| a + b);
    let sub = |a: Lane, b: Lane| zip(a, b, |a, b| a - b);
    let n = N as isize;
    // The sum of the taps around the first sample; each next one drops a tap and takes one.
    let mut window = [0; LINES];
    for j in -n..=n {
        window = add(window, at(-n + j));
    }
    let mut out = [[0; LINES]; 14];
    for (slot, i) in out.iter_mut().zip(-n..n) {
        let total = add(window, at(i));
        *slot = map(total, |t| (t + (1 << (log2_size - 1))) >> log2_size);
        window = add(sub(window, at(i - n)), at(i + 1 + n));
    }
    out
}

/// Filters the eight samples each side of an edge on eight lines (`v[ 7 ]` is `p0`,
/// `v[ 8 ]` is `q0`), with a filter of `size` at most (0 for 4 samples, 1 for 8, 2 for 16).
#[inline(always)]
pub(crate) fn filter(v: &mut [Lane; 16], size: u8, k: Strength) {
    let m = masks(v, size, k);
    let and = |a: Lane, b: Lane| zip(a, b, |a, b| a & b);
    let any = |a: Lane| a.iter().fold(0, |all, &m| all | m) != 0;
    // Most edges need no filter on any line, or not the widest ones.
    if !any(m.filter) {
        return;
    }
    let old = *v;
    let flat = and(m.filter, m.flat);
    let all_flat = size > 0 && flat == [-1; LINES];
    if !all_flat {
        let [op1, op0, oq0, oq1] = narrow(v, m.hev, k.bit_depth);
        for (slot, new) in v.iter_mut().skip(6).zip([op1, op0, oq0, oq1]) {
            *slot = select(m.filter, new, *slot);
        }
    }
    if size == 0 || !any(flat) {
        return;
    }
    let eight = wide::<3>(&old, 3);
    for (slot, new) in v.iter_mut().skip(5).zip(eight).take(6) {
        *slot = select(flat, new, *slot);
    }
    let flat2 = and(flat, m.flat2);
    if size == 1 || !any(flat2) {
        return;
    }
    let sixteen = wide::<7>(&old, 4);
    for (slot, new) in v.iter_mut().skip(1).zip(sixteen) {
        *slot = select(flat2, new, *slot);
    }
}

#[cfg(test)]
mod tests {
    use super::super::lines;
    use super::*;

    /// Samples that are flat, steep or noisy by turns, from `seed`.
    fn samples(seed: &mut u64, bit_depth: u32) -> [Lane; 16] {
        let mut next = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            (*seed >> 33) as i32
        };
        let max = (1 << bit_depth) - 1;
        let mut v = [[0; LINES]; 16];
        for line in 0..LINES {
            let base = next() & max;
            let spread = [0, 1, 2, 6, 40, max][(next() % 6) as usize] << (bit_depth - 8).min(2);
            let step = [0, 0, 3, 30][(next() % 4) as usize];
            for (k, lane) in v.iter_mut().enumerate() {
                let noise = if spread > 0 {
                    next() % (spread + 1) - spread / 2
                } else {
                    0
                };
                let edge = if k >= 8 { step } else { 0 };
                lane[line] = (base + noise + edge).clamp(0, max);
            }
        }
        v
    }

    #[test]
    fn eight_lines_at_once_are_the_lines_one_by_one() {
        let mut seed = 0x1234_5678_9ABC_DEF1;
        let mut used = [0usize; 4];
        for round in 0..6000 {
            let bit_depth = [8, 10, 12][round % 3];
            let lvl = (round * 7 % 64) as i32;
            let k = Strength {
                limit: (lvl >> (round % 3)).clamp(1, 9),
                blimit: 2 * (lvl + 2) + 1,
                thresh: lvl >> 4,
                bit_depth,
            };
            let size = (round % 3) as u8;
            let v = samples(&mut seed, bit_depth);
            let mut lanes = v;
            filter(&mut lanes, size, k);
            for line in 0..LINES {
                let mut one: [i32; 16] = std::array::from_fn(|i| v[i][line]);
                used[[0, 0, 1, 2, 0, 0, 0, 3][lines::filter(&mut one, size, k)]] += 1;
                let got: [i32; 16] = std::array::from_fn(|i| lanes[i][line]);
                assert_eq!(got, one, "round {round}, line {line}, size {size}");
            }
        }
        // Lines left alone, and each of the three filters.
        assert!(used.iter().all(|&n| n > 500), "{used:?}");
    }
}
