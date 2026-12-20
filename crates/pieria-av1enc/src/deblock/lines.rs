//! The sample filtering process (7.14.6) for several lines of samples across an edge at
//! once: the four lines of one edge, or the eight of two edges side by side that are
//! filtered alike. Each line reads and changes only its own samples, so the lines are worked
//! out side by side, every step for all of them with no branch between them: loops the
//! compiler turns into vector instructions. A line's values are held in 16 bits, which
//! every step fits: samples are of 10 bits at most, so the widest filter's sum of 16 of them
//! and its rounding stays under 2^15, as does three times a difference of two in the narrow
//! one. The results are those of [`super::filter_sample`] line by line, which the tests
//! compare.

use super::Strength;
use crate::plane::Samples;

/// One value for each of `N` lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lanes<const N: usize>(pub(crate) [i16; N]);

/// The lines' samples `p6` to `q6`: index `7 + k` holds those `k` steps past the edge.
pub(crate) type Lines<const N: usize> = [Lanes<N>; 14];

impl<const N: usize> Lanes<N> {
    /// `value` in every line.
    #[inline]
    fn all(value: i16) -> Self {
        Self([value; N])
    }

    /// `f` of each line's value.
    #[inline]
    fn map(self, f: impl Fn(i16) -> i16) -> Self {
        Self(self.0.map(f))
    }

    /// `f` of each line's values in `self` and `other`.
    #[inline]
    fn with(self, other: Self, f: impl Fn(i16, i16) -> i16) -> Self {
        let mut out = [0; N];
        for ((o, a), b) in out.iter_mut().zip(self.0).zip(other.0) {
            *o = f(a, b);
        }
        Self(out)
    }

    /// The absolute difference from `other`.
    #[inline]
    fn apart(self, other: Self) -> Self {
        self.with(other, |a, b| (a - b).abs())
    }

    /// All ones in the lines whose value is above `limit`, zero in the others.
    #[inline]
    fn above(self, limit: i16) -> Self {
        self.map(|v| -i16::from(v > limit))
    }

    /// The lines' bits of `self` or of `other`.
    #[inline]
    fn or(self, other: Self) -> Self {
        self.with(other, |a, b| a | b)
    }

    /// The lines' bits of `self` and of `other`.
    #[inline]
    fn and(self, other: Self) -> Self {
        self.with(other, |a, b| a & b)
    }

    /// The lines' bits turned over.
    #[inline]
    fn not(self) -> Self {
        self.map(|v| !v)
    }

    /// `then` in the lines where `self` is all ones, `other` where it is zero.
    #[inline]
    fn pick(self, then: Self, other: Self) -> Self {
        let mut out = [0; N];
        for (((o, m), a), b) in out.iter_mut().zip(self.0).zip(then.0).zip(other.0) {
            *o = (a & m) | (b & !m);
        }
        Self(out)
    }

    /// Whether any line is set.
    #[inline]
    fn any(self) -> bool {
        self.0.iter().fold(0, |a, &b| a | b) != 0
    }
}

/// The samples `k` steps from the edge.
#[inline]
fn tap<const N: usize>(s: &Lines<N>, k: isize) -> Lanes<N> {
    s.get((k + 7) as usize).copied().unwrap_or(Lanes::all(0))
}

/// What the filter mask process (7.14.6.2) finds, a line each.
struct Masks<const N: usize> {
    hev: Lanes<N>,
    filter: Lanes<N>,
    flat: Lanes<N>,
    flat2: Lanes<N>,
}

/// The filter mask process (7.14.6.2) for an edge filtered at `size`.
fn masks<const N: usize>(
    s: &Lines<N>,
    size: usize,
    chroma: bool,
    st: Strength,
    bit_depth: u8,
) -> Masks<N> {
    let shift = u32::from(bit_depth) - 8;
    let q = |i: isize| tap(s, i);
    let p = |i: isize| tap(s, -1 - i);
    let thresh = (st.thresh << shift) as i16;
    let (limit, blimit) = ((st.limit << shift) as i16, (st.blimit << shift) as i16);
    let (p10, q10) = (p(1).apart(p(0)), q(1).apart(q(0)));
    let hev = p10.above(thresh).or(q10.above(thresh));
    let across = p(0)
        .apart(q(0))
        .with(p(1).apart(q(1)), |a, b| a * 2 + b / 2);
    let mut mask = p10.above(limit).or(q10.above(limit));
    mask = mask.or(across.above(blimit));
    // `filterLen` is 4 at size 4, 6 for chroma past it, and 8 or 16 for luma.
    if size > 4 {
        mask = mask.or(p(2).apart(p(1)).above(limit));
        mask = mask.or(q(2).apart(q(1)).above(limit));
    }
    if size > 4 && !chroma {
        mask = mask.or(p(3).apart(p(2)).above(limit));
        mask = mask.or(q(3).apart(q(2)).above(limit));
    }
    let one = 1 << shift;
    let uneven = |range: std::ops::RangeInclusive<isize>| {
        let mut over = Lanes::all(0);
        for i in range {
            over = over.or(p(i).apart(p(0)).above(one));
            over = over.or(q(i).apart(q(0)).above(one));
        }
        over
    };
    let none = Lanes::all(0);
    let flat = if size >= 8 {
        uneven(if chroma { 1..=2 } else { 1..=3 }).not()
    } else {
        none
    };
    let flat2 = if size >= 16 {
        uneven(4..=6).not()
    } else {
        none
    };
    Masks {
        hev,
        filter: mask.not(),
        flat,
        flat2,
    }
}

/// The narrow filter process (7.14.6.3): the new `p1`, `p0`, `q0` and `q1`.
fn narrow<const N: usize>(s: &Lines<N>, hev: Lanes<N>, bit_depth: u8) -> [Lanes<N>; 4] {
    let half = 0x80 << (bit_depth - 8);
    let lo = -(1 << (bit_depth - 1));
    let hi = (1 << (bit_depth - 1)) - 1;
    let c = |v: Lanes<N>| v.map(|v| v.clamp(lo, hi));
    let signed = |k: isize| tap(s, k).map(|v| v - half);
    let (ps1, ps0, qs0, qs1) = (signed(-2), signed(-1), signed(0), signed(1));
    let filter = c(ps1.with(qs1, |a, b| a - b)).and(hev);
    let step = qs0.with(ps0, |a, b| 3 * (a - b));
    let filter = c(filter.with(step, |a, b| a + b));
    let filter1 = c(filter.map(|v| v + 4)).map(|v| v >> 3);
    let filter2 = c(filter.map(|v| v + 3)).map(|v| v >> 3);
    let back = |v: Lanes<N>| v.map(|v| v + half);
    let p0 = back(c(ps0.with(filter2, |a, b| a + b)));
    let q0 = back(c(qs0.with(filter1, |a, b| a - b)));
    // Without high edge variance the outer samples move by half as much.
    let f = filter1.map(|v| (v + 1) >> 1);
    let p1 = hev.pick(tap(s, -2), back(c(ps1.with(f, |a, b| a + b))));
    let q1 = hev.pick(tap(s, 1), back(c(qs1.with(f, |a, b| a - b))));
    [p1, p0, q0, q1]
}

/// The wide filter process (7.14.6.4) with `n` taps each side, `n2` of them doubled, and
/// `log2_size`: the new samples from `-n` to `n - 1`.
fn wide<const N: usize>(s: &Lines<N>, n: isize, n2: isize, log2_size: u32) -> [Lanes<N>; 12] {
    let mut f = [Lanes::all(0); 12];
    for (i, out) in (-n..n).zip(f.iter_mut()) {
        let mut t = Lanes::all(1 << (log2_size - 1));
        for j in -n..=n {
            let k = (i + j).clamp(-(n + 1), n);
            let weight = if j.abs() <= n2 { 2 } else { 1 };
            t = t.with(tap(s, k), |a, b| a + b * weight);
        }
        *out = t.map(|v| v >> log2_size);
    }
    f
}

/// Puts `new`, the samples from `-n` on, into `s` in the lines `lines` marks.
fn put<const N: usize>(s: &mut Lines<N>, lines: Lanes<N>, n: isize, new: &[Lanes<N>]) {
    for (k, &v) in (-n..n).zip(new) {
        if let Some(t) = s.get_mut((k + 7) as usize) {
            *t = lines.pick(v, *t);
        }
    }
}

/// The sample filtering process (7.14.6) on the lines `s` of an edge filtered at `size`
/// (4, 8 or 16) in a luma or `chroma` plane. Gives how many samples each side of the edge
/// may have changed: none past that did.
pub(crate) fn filter<const N: usize>(
    s: &mut Lines<N>,
    size: usize,
    chroma: bool,
    st: Strength,
    depth: u8,
) -> isize {
    let m = masks(s, size, chroma, st, depth);
    if !m.filter.any() {
        return 0;
    }
    let flat = m.filter.and(m.flat);
    let widest = flat.and(m.flat2);
    let wider = flat.and(widest.not());
    let narrowly = m.filter.and(flat.not());
    let before = *s;
    let mut reach = 0;
    if narrowly.any() {
        put(s, narrowly, 2, &narrow(&before, m.hev, depth));
        reach = 2;
    }
    if wider.any() {
        let n = if chroma { 2 } else { 3 };
        put(s, wider, n, &wide(&before, n, isize::from(chroma), 3));
        reach = reach.max(n);
    }
    if widest.any() {
        put(s, widest, 6, &wide(&before, 6, 1, 4));
        reach = 6;
    }
    reach
}

/// Where an edge's lines lie in a plane.
#[derive(Debug, Clone, Copy)]
pub(super) struct At {
    /// The first line's first sample past the edge (`q0`): its column.
    pub(super) x: usize,
    /// Its row.
    pub(super) y: usize,
    /// Whether the edge is vertical: the lines are then rows, else columns.
    pub(super) vertical: bool,
    /// How many samples each side of the edge the filter reads.
    pub(super) reach: usize,
}

/// The four lines at `at` of `p`; none if the plane doesn't hold them all.
pub(super) fn gather(p: &impl Samples, at: At) -> Option<Lines<4>> {
    const N: usize = 4;
    let mut s = [Lanes::all(0); 14];
    let first = 7usize.checked_sub(at.reach)?;
    let taps = s.get_mut(first..first + 2 * at.reach)?;
    if at.vertical {
        let x = at.x.checked_sub(at.reach)?;
        let (block, stride) = p.block(x, at.y, 2 * at.reach, N)?;
        for (line, row) in block.chunks(stride).enumerate() {
            for (t, &v) in taps.iter_mut().zip(row) {
                if let Some(t) = t.0.get_mut(line) {
                    *t = v as i16;
                }
            }
        }
    } else {
        let y = at.y.checked_sub(at.reach)?;
        let (block, stride) = p.block(at.x, y, N, 2 * at.reach)?;
        for (t, row) in taps.iter_mut().zip(block.chunks(stride)) {
            let row: &[u16; N] = row.first_chunk()?;
            *t = Lanes(row.map(|v| v as i16));
        }
    }
    Some(s)
}

/// Puts the samples of `s` up to `changed` each side of the edge back into `p` at `at`,
/// where [`gather`] took them from.
pub(super) fn scatter(p: &mut impl Samples, at: At, s: &Lines<4>, changed: usize) {
    const N: usize = 4;
    let changed = changed.min(7);
    let Some(taps) = s.get(7 - changed..7 + changed) else {
        return;
    };
    if at.vertical {
        let x = at.x.saturating_sub(changed);
        let Some((block, stride)) = p.block_mut(x, at.y, 2 * changed, N) else {
            return;
        };
        for (line, row) in block.chunks_mut(stride).enumerate() {
            for (d, t) in row.iter_mut().zip(taps) {
                *d = t.0.get(line).copied().unwrap_or(0) as u16;
            }
        }
    } else {
        let y = at.y.saturating_sub(changed);
        let Some((block, stride)) = p.block_mut(at.x, y, N, 2 * changed) else {
            return;
        };
        for (row, t) in block.chunks_mut(stride).zip(taps) {
            for (d, &v) in row.iter_mut().zip(&t.0) {
                *d = v as u16;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Edge, Strength, filter_sample};
    use super::{At, filter, gather, scatter};
    use crate::ec::tests::Lcg;
    use crate::plane::Plane;

    /// A 32 × 32 plane of samples within `spread` of a level each side of column or row 16.
    fn plane(rng: &mut Lcg, max: u32, spread: u32, vertical: bool) -> Plane {
        let mut p = Plane::new(32, 32, 0);
        let levels = [rng.next() % (max + 1), rng.next() % (max + 1)];
        for y in 0..32 {
            for x in 0..32 {
                let side = usize::from(if vertical { x >= 16 } else { y >= 16 });
                let v = levels[side] + rng.next() % (spread + 1);
                p.set(x, y, v.min(max) as u16);
            }
        }
        p
    }

    #[test]
    fn four_lines_at_once_filter_as_one_at_a_time() {
        let mut rng = Lcg(77);
        let mut changed_edges = [0usize; 4];
        for case in 0..40_000 {
            let bit_depth = if case % 2 == 0 { 8 } else { 10 };
            let max = (1u32 << bit_depth) - 1;
            let vertical = rng.next().is_multiple_of(2);
            let chroma = rng.next().is_multiple_of(3);
            let size = [4, 8, if chroma { 8 } else { 16 }][rng.next() as usize % 3];
            // Mostly near-flat sides, some a small step apart, so every filter is reached.
            let spread = [0, 1, 2, 5, 40][rng.next() as usize % 5] << (bit_depth - 8);
            let mut one = plane(&mut rng, max, spread, vertical);
            if rng.next().is_multiple_of(2) {
                // The two sides a few levels apart.
                let step = rng.next() % (12 << (bit_depth - 8));
                let level = rng.next() % (max - step + 1);
                for y in 0..32 {
                    for x in 0..32 {
                        let far = if vertical { x >= 16 } else { y >= 16 };
                        let v = level + u32::from(far) * step + rng.next() % (spread + 1);
                        one.set(x, y, v.min(max) as u16);
                    }
                }
            }
            let mut four = one.clone();
            let st = Strength::new((rng.next() % 64) as u8, (rng.next() % 8) as u8);
            let along = 4 * (rng.next() as usize % 7);
            let (x, y) = if vertical { (16, along) } else { (along, 16) };
            for i in 0..4 {
                let edge = Edge {
                    x: x + if vertical { 0 } else { i },
                    y: y + if vertical { i } else { 0 },
                    across: (usize::from(vertical), usize::from(!vertical)),
                    size,
                    chroma,
                };
                filter_sample(&mut one, edge, st, bit_depth);
            }
            let reach = match size {
                4 => 2,
                8 if chroma => 3,
                8 => 4,
                _ => 7,
            };
            let at = At {
                x,
                y,
                vertical,
                reach,
            };
            let mut lines = gather(&four, at).expect("the plane holds the lines");
            let changed = filter(&mut lines, size, chroma, st, bit_depth);
            scatter(&mut four, at, &lines, changed.unsigned_abs());
            for yy in 0..32 {
                assert_eq!(
                    one.row(0, yy, 32),
                    four.row(0, yy, 32),
                    "case {case}: size {size}, chroma {chroma}, vertical {vertical}, row {yy}"
                );
            }
            let kind = match changed {
                0 => 0,
                2 => 1,
                6 => 3,
                _ => 2,
            };
            changed_edges[kind] += 1;
        }
        // Every filter was reached, and edges left alone too.
        assert!(changed_edges.iter().all(|&n| n > 500), "{changed_edges:?}");
    }

    #[test]
    fn lines_a_window_does_not_hold_are_not_gathered() {
        let window = Plane::window(8, 8, 16, 16);
        let at = |x, y, vertical| At {
            x,
            y,
            vertical,
            reach: 4,
        };
        assert!(gather(&window, at(12, 8, true)).is_some());
        // Reaching left of the window, past its last row, and above it.
        assert!(gather(&window, at(10, 8, true)).is_none());
        assert!(gather(&window, at(12, 21, true)).is_none());
        assert!(gather(&window, at(8, 10, false)).is_none());
        assert!(gather(&window, at(8, 12, false)).is_some());
    }
}
