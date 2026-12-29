//! The loop filter's sample filtering (7.14.6) for places along an edge side by side: the
//! samples across the edge are held as lines, one [`Lanes`] for each distance from it. Every
//! filter an edge may need is worked out for all places where one of them takes it, and each
//! place keeps its own.

use std::array::from_fn;

#[cfg(test)]
use super::Strength;
use crate::picture::Either;
use crate::plane::Sample;
use crate::util::at;

/// The samples at one distance from the edge, one for each place, or a mask of them: -1 or 0.
/// Samples have 10 bits at most, and no sum of them here leaves 16.
pub(crate) trait Lanes: Copy {
    /// What says that the processor has the instructions these lanes are worked on with. None
    /// are made without it.
    type Has: Copy;
    /// What these were made with.
    fn has(self) -> Self::Has;
    /// `v` at every place.
    fn splat(has: Self::Has, v: i16) -> Self;
    /// The sum at each place.
    fn plus(self, other: Self) -> Self;
    /// The difference at each place.
    fn minus(self, other: Self) -> Self;
    /// The larger at each place.
    fn larger(self, other: Self) -> Self;
    /// The smaller at each place.
    fn smaller(self, other: Self) -> Self;
    /// Each halved `BY` times, rounded down.
    fn halved<const BY: i32>(self) -> Self;
    /// What is set in both.
    fn and(self, other: Self) -> Self;
    /// `other` where the mask isn't set, 0 where it is.
    fn cleared(self, other: Self) -> Self;
    /// The mask of the places where it is more than `other`.
    fn exceeds(self, other: Self) -> Self;
    /// Whether the mask is set anywhere.
    fn any(self) -> bool;
}

/// [`Lanes`] that eight rows of eight samples turn into.
pub(crate) trait Eight: Lanes {
    /// The samples `from`.
    fn load(has: Self::Has, from: &[u16; 8]) -> Self;
    /// `a` at the first four places and `b` at the others.
    #[inline(always)]
    fn halves(has: Self::Has, a: u16, b: u16) -> Self {
        Self::load(has, &[a, a, a, a, b, b, b, b])
    }
    /// The samples held.
    fn store(self) -> [u16; 8];
    /// The first eight samples of `row`, those past its end 0.
    #[inline(always)]
    fn take<T: Sample>(has: Self::Has, row: &[T]) -> Self {
        Self::load(has, &eight(row))
    }
    /// Writes the samples held to `row`, as far as it goes: the low bits of each that a sample
    /// has.
    #[inline(always)]
    fn give<T: Sample>(self, row: &mut [T]) {
        put_eight(row, self.store());
    }
    /// The rows of eight by eight samples turned into its columns.
    fn turned(rows: [Self; 8]) -> [Self; 8];
}

/// Eight samples from `row`, those past its end 0.
#[inline(always)]
pub(crate) fn eight<T: Sample>(row: &[T]) -> [u16; 8] {
    #[inline(always)]
    fn widened<S: Copy + Into<u16>>(row: &[S]) -> [u16; 8] {
        if let Some(row) = row.first_chunk::<8>() {
            return row.map(Into::into);
        }
        let mut some = [0; 8];
        some.iter_mut().zip(row).for_each(|(to, &v)| *to = v.into());
        some
    }
    match T::either(row) {
        Either::Bytes(row) => widened(row),
        Either::Words(row) => widened(row),
    }
}

/// Writes `from` to `row`, as far as it goes: the low bits of each that a sample has.
#[inline(always)]
pub(crate) fn put_eight<T: Sample>(row: &mut [T], from: [u16; 8]) {
    match T::either_mut(row) {
        Either::Bytes(row) => row.iter_mut().zip(from).for_each(|(to, v)| *to = v as u8),
        Either::Words(row) => row.iter_mut().zip(from).for_each(|(to, v)| *to = v),
    }
}

/// Work on the lanes of eight places.
pub(crate) trait Job {
    /// Does the work on lanes of type `V`. To be inlined, so that it is compiled for the
    /// instructions they use.
    fn run<V: Eight>(self, has: V::Has);
}

/// The lines across an edge: `p6` to `p0`, then `q0` to `q6`. A filter that reads fewer
/// leaves the outer ones alone.
pub(crate) type Lines<V = [i16; 4]> = [V; 14];

/// Where `q0` is in [`Lines`].
pub(crate) const EDGE: usize = 7;

/// How many samples each side of an edge a filter of length `LEN` (4, 6, 8 or 16) reads.
pub(crate) const fn reach(len: usize) -> usize {
    match len {
        4 => 2,
        6 => 3,
        8 => 4,
        _ => 7,
    }
}

/// What was used at the places of an edge: the narrow filter at some, a wide one of 8 (or 6
/// for chroma) at some, the one of 16 at some.
pub(crate) type Used = [bool; 3];

/// `limit`, `blimit` and `thresh` at each place, at the bit depth of the samples. A place that
/// isn't to be filtered has limits below 0.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits<V> {
    pub(crate) limit: V,
    pub(crate) blimit: V,
    pub(crate) thresh: V,
}

#[inline(always)]
fn far<V: Lanes>(a: V, b: V) -> V {
    a.minus(b).larger(b.minus(a))
}

/// `a` where `mask` is set, `b` elsewhere.
#[inline(always)]
fn pick<V: Lanes>(mask: V, a: V, b: V) -> V {
    // The two have no place in common, so that their sum is both.
    mask.and(a).plus(mask.cleared(b))
}

/// The narrow filter process (7.14.6.3): `p1`, `p0`, `q0` and `q1` filtered, `hev` the places
/// of high edge variance.
#[inline(always)]
pub(crate) fn narrow<V: Lanes>([p1, p0, q0, q1]: [V; 4], hev: V, depth: u32) -> [V; 4] {
    let half = 1i16 << (depth - 1);
    let splat = |v: i16| V::splat(p1.has(), v);
    let (least, most) = (splat(-half), splat(half - 1));
    let clamp = |v: V| v.larger(least).smaller(most);
    let half = splat(half);
    // Differences of samples are the same with `half` taken off both.
    let base = clamp(p1.minus(q1)).and(hev);
    let step = q0.minus(p0);
    let filter = clamp(base.plus(step.plus(step).plus(step)));
    let filter1 = clamp(filter.plus(splat(4))).halved::<3>();
    let filter2 = clamp(filter.plus(splat(3))).halved::<3>();
    let outer = hev.cleared(filter1.plus(splat(1)).halved::<1>());
    let moved = |v: V, by: V| clamp(v.minus(half).plus(by)).plus(half);
    let back = |v: V, by: V| clamp(v.minus(half).minus(by)).plus(half);
    [
        moved(p1, outer),
        moved(p0, filter2),
        back(q0, filter1),
        back(q1, outer),
    ]
}

/// The wide filter process (7.14.6.4) with `N` samples changed each side of the edge, `TWICE`
/// the neighbours of a sample each side that count twice as it does itself; the taps sum to
/// `1 << LOG2`. Gives the lines from the outermost before the edge on.
#[inline(always)]
fn widely<V: Lanes, const N: usize, const TWICE: usize, const LOG2: i32>(
    lines: &Lines<V>,
) -> [V; 12] {
    let [p6, ..] = lines;
    let splat = |v: i16| V::splat(p6.has(), v);
    // Lines past the last one read are held at it.
    let line = |i: usize| {
        let i = i.clamp(EDGE - N - 1, EDGE + N);
        lines.get(i).copied().unwrap_or(splat(0))
    };
    let mut sum = splat(1 << (LOG2 - 1));
    let first = EDGE - N;
    for i in 0..=2 * N {
        sum = sum.plus(line((first + i).saturating_sub(N)));
    }
    let mut out = [splat(0); 12];
    for (i, out) in (first..).zip(out.iter_mut().take(2 * N)) {
        let twice = (i - TWICE..=i + TWICE).fold(sum, |all, j| all.plus(line(j)));
        *out = twice.halved::<LOG2>();
        // The mean of the next sample takes one line in and leaves one out.
        sum = sum.plus(line(i + N + 1)).minus(line(i.saturating_sub(N)));
    }
    out
}

/// Puts the lines a wide filter gave where `mask` is set.
#[inline(always)]
fn put_wide<V: Lanes, const N: usize>(lines: &mut Lines<V>, filtered: &[V; 12], mask: V) {
    let inner = lines.iter_mut().skip(EDGE - N).take(2 * N);
    for (line, &filtered) in inner.zip(filtered) {
        *line = pick(mask, filtered, *line);
    }
}

/// The sample filtering process at the places of an edge, with filters of up to `LEN` samples
/// (4, 6 for chroma, 8 or 16).
#[inline(always)]
pub(crate) fn filtered<V: Lanes, const LEN: usize>(
    lines: &mut Lines<V>,
    s: &Limits<V>,
    depth: u32,
) -> Used {
    let [p6, p5, p4, p3, p2, p1, p0, q0, q1, q2, q3, q4, q5, q6] = *lines;
    let splat = |v: i16| V::splat(p0.has(), v);
    let (one, zero) = (splat(1 << (depth - 8)), splat(0));
    let inner = far(p1, p0).larger(far(q1, q0));
    let mut rough = inner;
    let mut from_edge = inner;
    if LEN >= 6 {
        rough = rough.larger(far(p2, p1)).larger(far(q2, q1));
        from_edge = from_edge.larger(far(p2, p0)).larger(far(q2, q0));
    }
    if LEN >= 8 {
        rough = rough.larger(far(p3, p2)).larger(far(q3, q2));
        from_edge = from_edge.larger(far(p3, p0)).larger(far(q3, q0));
    }
    let across = far(p0, q0);
    let step = across.plus(across).plus(far(p1, q1).halved::<1>());
    let not = |mask: V| mask.cleared(splat(-1));
    let filtered = not(rough.exceeds(s.limit)).and(not(step.exceeds(s.blimit)));
    if !filtered.any() {
        return [false; 3];
    }
    let flat = if LEN >= 6 {
        from_edge.exceeds(one).cleared(filtered)
    } else {
        zero
    };
    let flat2 = if LEN == 16 && flat.any() {
        let before = far(p4, p0).larger(far(p5, p0)).larger(far(p6, p0));
        let after = far(q4, q0).larger(far(q5, q0)).larger(far(q6, q0));
        before.larger(after).exceeds(one).cleared(flat)
    } else {
        zero
    };
    let before = *lines;
    let small = flat.cleared(filtered);
    let used_small = small.any();
    if used_small {
        let four = narrow([p1, p0, q0, q1], inner.exceeds(s.thresh), depth);
        let places = lines.iter_mut().skip(EDGE - 2);
        for (line, four) in places.zip(four) {
            *line = pick(small, four, *line);
        }
    }
    let middle = flat2.cleared(flat);
    let used_middle = middle.any();
    if used_middle {
        if LEN == 6 {
            put_wide::<V, 2>(lines, &widely::<V, 2, 1, 3>(&before), middle);
        } else {
            put_wide::<V, 3>(lines, &widely::<V, 3, 0, 3>(&before), middle);
        }
    }
    let used_flat2 = flat2.any();
    if used_flat2 {
        put_wide::<V, 6>(lines, &widely::<V, 6, 1, 4>(&before), flat2);
    }
    [used_small, used_middle, used_flat2]
}

/// [`filtered`] of four places of one strength.
#[cfg(test)]
pub(super) fn filter<const LEN: usize>(lines: &mut Lines, s: &Strength, depth: u32) -> Used {
    let [limit, blimit, thresh] =
        [s.limit, s.blimit, s.thresh].map(|v| [(v << (depth - 8)) as i16; 4]);
    let limits = Limits {
        limit,
        blimit,
        thresh,
    };
    filtered::<_, LEN>(lines, &limits, depth)
}

/// [`widely`] at four places, the taps summing to `1 << log2`.
#[cfg(test)]
pub(super) fn wide<const N: usize, const TWICE: usize>(lines: &Lines, log2: u32) -> [[i16; 4]; 12] {
    match log2 {
        3 => widely::<_, N, TWICE, 3>(lines),
        _ => widely::<_, N, TWICE, 4>(lines),
    }
}

/// `f` of the values at each place.
#[inline(always)]
fn on<const N: usize>(a: [i16; N], b: [i16; N], f: impl Fn(i16, i16) -> i16) -> [i16; N] {
    from_fn(|i| f(at(&a, i), at(&b, i)))
}

impl<const N: usize> Lanes for [i16; N] {
    type Has = ();

    #[inline(always)]
    fn has(self) {}

    #[inline(always)]
    fn splat((): (), v: i16) -> Self {
        [v; N]
    }

    #[inline(always)]
    fn plus(self, other: Self) -> Self {
        on(self, other, |a, b| a + b)
    }

    #[inline(always)]
    fn minus(self, other: Self) -> Self {
        on(self, other, |a, b| a - b)
    }

    #[inline(always)]
    fn larger(self, other: Self) -> Self {
        on(self, other, |a, b| a.max(b))
    }

    #[inline(always)]
    fn smaller(self, other: Self) -> Self {
        on(self, other, |a, b| a.min(b))
    }

    #[inline(always)]
    fn halved<const BY: i32>(self) -> Self {
        self.map(|v| v >> BY)
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        on(self, other, |a, b| a & b)
    }

    #[inline(always)]
    fn cleared(self, other: Self) -> Self {
        on(self, other, |mask, b| !mask & b)
    }

    #[inline(always)]
    fn exceeds(self, other: Self) -> Self {
        on(self, other, |a, b| -i16::from(a > b))
    }

    #[inline(always)]
    fn any(self) -> bool {
        self.iter().fold(0, |all, m| all | m) != 0
    }
}

impl Eight for [i16; 8] {
    #[inline(always)]
    fn load((): (), from: &[u16; 8]) -> Self {
        from.map(|v| v as i16)
    }

    #[inline(always)]
    fn store(self) -> [u16; 8] {
        self.map(|v| v as u16)
    }

    #[inline(always)]
    fn turned(rows: [Self; 8]) -> [Self; 8] {
        let mut out = [[0; 8]; 8];
        for (i, row) in rows.iter().enumerate() {
            for (out, &v) in out.iter_mut().zip(row) {
                out.iter_mut().skip(i).take(1).for_each(|o| *o = v);
            }
        }
        out
    }
}
