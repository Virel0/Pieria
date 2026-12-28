//! The sample filtering process (8.8.5) for samples of 8 bits on sixteen places along an
//! edge at once, a byte for each ([`Bytes`]). The first eight places and the others may have
//! levels and filter sizes of their own, as two blocks side by side do ([`Side`]). The
//! choices and the narrow filter stay in bytes; the wide filters, whose sums need more, are
//! worked out in 16 bits on each half.
//!
//! The narrow filter's numbers are held to 8 bits with a sign at each step, which is the
//! arithmetic that tops out in bytes. Its one sum that isn't of two numbers,
//! `filter + 3 * (qs0 - ps0)`, is added a step at a time: the three steps go the same way,
//! so once the sum has topped out it stays there, as the whole sum held once would be.
//!
//! Each step is written out rather than looped over: the compiler then keeps the lanes in
//! registers, which it doesn't through loops over arrays of them.

use crate::simd::Lanes;
use crate::simd::bytes::Bytes;
use crate::simd::window::Window;

/// What the edges of blocks of a level are filtered with (8.8.4), each for eight places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Strength {
    pub(crate) limit: [u8; 8],
    pub(crate) blimit: [u8; 8],
    pub(crate) thresh: [u8; 8],
}

/// How the eight places of one block along an edge are filtered.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Side<'a> {
    pub(crate) k: &'a Strength,
    /// How far a filter reaches at most: 0 for none, 1 for 4 samples, 2 for 8, 3 for 16.
    pub(crate) reach: u8,
}

/// The two halves of a lane of bytes in 16 bits.
type Halves<B> = [<B as Bytes>::Half; 2];

/// All ones in eight places if `yes`.
#[inline(always)]
fn whole(yes: bool) -> &'static [u8; 8] {
    if yes { &[0xFF; 8] } else { &[0; 8] }
}

/// The narrow filter process (8.8.5.2): `p1`, `p0`, `q0` and `q1` filtered where `inside`
/// is all ones; `calm` is all ones where the edge has no high variance. A filter of 0 leaves a
/// sample as it is.
#[inline(always)]
fn narrow<B: Bytes>(has: B::Has, [p1, p0, q0, q1]: [B; 4], inside: B, calm: B) -> [B; 4] {
    let bias = B::splat(has, 0x80);
    let (ps1, ps0) = (p1.differing(bias), p0.differing(bias));
    let (qs0, qs1) = (q0.differing(bias), q1.differing(bias));
    let step = qs0.signed_minus(ps0);
    let filter = ps1.signed_minus(qs1).without(calm);
    let filter = filter.signed_plus(step).signed_plus(step).signed_plus(step);
    let filter = filter.and(inside);
    let filter1 = filter.signed_plus(B::splat(has, 4)).signed_eighth();
    let filter2 = filter.signed_plus(B::splat(has, 3)).signed_eighth();
    let outer = filter1.signed_half_up().and(calm);
    [
        ps1.signed_plus(outer).differing(bias),
        ps0.signed_plus(filter2).differing(bias),
        qs0.signed_minus(filter1).differing(bias),
        qs1.signed_minus(outer).differing(bias),
    ]
}

#[inline(always)]
fn plus<V: Lanes>(a: [V; 2], b: [V; 2]) -> [V; 2] {
    [a[0].plus(b[0]), a[1].plus(b[1])]
}

/// The sum of the taps around a sample from that around the one before: two samples taken,
/// two dropped.
#[inline(always)]
fn moved<V: Lanes>(sum: [V; 2], [a, b]: [[V; 2]; 2], [c, d]: [[V; 2]; 2]) -> [V; 2] {
    let one = |i: V, a: V, b: V, c: V, d: V| i.plus(a.minus(c)).plus(b.minus(d));
    [
        one(sum[0], a[0], b[0], c[0], d[0]),
        one(sum[1], a[1], b[1], c[1], d[1]),
    ]
}

/// `sum` shifted down by `N`.
#[inline(always)]
fn down<B: Bytes, const N: u32>([low, high]: Halves<B>) -> B {
    B::joined([low.shr_unsigned(N), high.shr_unsigned(N)])
}

/// The wide filter process (8.8.5.3) with three samples each side of the middle one: `p2`
/// to `q2` from `p3` to `q3`.
#[inline(always)]
fn wide8<B: Bytes>(has: B::Has, v: [B; 8]) -> [B; 6] {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v;
    let (p3, p2, p1, p0) = (p3.halves(), p2.halves(), p1.halves(), p0.halves());
    let (q0, q1, q2, q3) = (q0.halves(), q1.halves(), q2.halves(), q3.halves());
    let round = <B::Half as Lanes>::splat(has, 4);
    let ends = plus(plus(p3, p3), plus(p3, p2));
    let near = plus(plus(p2, p1), plus(p0, q0));
    let a = plus(plus(ends, near), [round; 2]);
    let b = moved(a, [p1, q1], [p3, p2]);
    let c = moved(b, [p0, q2], [p3, p1]);
    let d = moved(c, [q0, q3], [p3, p0]);
    let e = moved(d, [q1, q3], [p2, q0]);
    let f = moved(e, [q2, q3], [p1, q1]);
    [
        down::<B, 3>(a),
        down::<B, 3>(b),
        down::<B, 3>(c),
        down::<B, 3>(d),
        down::<B, 3>(e),
        down::<B, 3>(f),
    ]
}

/// The wide filter process with seven samples each side of the middle one: `p6` to `q6`
/// from `p7` to `q7`, each where `flat` is all ones and as `old` has it elsewhere.
#[inline(always)]
fn wide16<B: Bytes>(has: B::Has, v: &[B; 16], flat: B, old: &[B; 16]) -> [B; 16] {
    let [
        p7,
        p6,
        p5,
        p4,
        p3,
        p2,
        p1,
        p0,
        q0,
        q1,
        q2,
        q3,
        q4,
        q5,
        q6,
        q7,
    ] = *v;
    let (p7, p6, p5, p4) = (p7.halves(), p6.halves(), p5.halves(), p4.halves());
    let (p3, p2, p1, p0) = (p3.halves(), p2.halves(), p1.halves(), p0.halves());
    let (q0, q1, q2, q3) = (q0.halves(), q1.halves(), q2.halves(), q3.halves());
    let (q4, q5, q6, q7) = (q4.halves(), q5.halves(), q6.halves(), q7.halves());
    let round = <B::Half as Lanes>::splat(has, 8);
    let two = plus(p7, p7);
    let ends = plus(plus(two, two), plus(two, p7));
    let near = plus(plus(plus(p6, p6), plus(p5, p4)), plus(p3, p2));
    let mut sum = plus(plus(ends, near), plus(plus(p1, p0), plus(q0, [round; 2])));
    let mut out = *old;
    out[1] = down::<B, 4>(sum).pick(flat, out[1]);
    sum = moved(sum, [p5, q1], [p7, p6]);
    out[2] = down::<B, 4>(sum).pick(flat, out[2]);
    sum = moved(sum, [p4, q2], [p7, p5]);
    out[3] = down::<B, 4>(sum).pick(flat, out[3]);
    sum = moved(sum, [p3, q3], [p7, p4]);
    out[4] = down::<B, 4>(sum).pick(flat, out[4]);
    sum = moved(sum, [p2, q4], [p7, p3]);
    out[5] = down::<B, 4>(sum).pick(flat, out[5]);
    sum = moved(sum, [p1, q5], [p7, p2]);
    out[6] = down::<B, 4>(sum).pick(flat, out[6]);
    sum = moved(sum, [p0, q6], [p7, p1]);
    out[7] = down::<B, 4>(sum).pick(flat, out[7]);
    sum = moved(sum, [q0, q7], [p7, p0]);
    out[8] = down::<B, 4>(sum).pick(flat, out[8]);
    sum = moved(sum, [q1, q7], [p6, q0]);
    out[9] = down::<B, 4>(sum).pick(flat, out[9]);
    sum = moved(sum, [q2, q7], [p5, q1]);
    out[10] = down::<B, 4>(sum).pick(flat, out[10]);
    sum = moved(sum, [q3, q7], [p4, q2]);
    out[11] = down::<B, 4>(sum).pick(flat, out[11]);
    sum = moved(sum, [q4, q7], [p3, q3]);
    out[12] = down::<B, 4>(sum).pick(flat, out[12]);
    sum = moved(sum, [q5, q7], [p2, q4]);
    out[13] = down::<B, 4>(sum).pick(flat, out[13]);
    sum = moved(sum, [q6, q7], [p1, q5]);
    out[14] = down::<B, 4>(sum).pick(flat, out[14]);
    out
}

/// What an edge's samples became.
pub(crate) enum Filtered<B> {
    /// What they were.
    Same,
    /// `p1` to `q1` may have changed.
    Two([B; 4]),
    /// `p2` to `q2` may have: they come with `p3` and `q3`.
    Three([B; 8]),
    /// `p6` to `q6` may have: they come with `p7` and `q7`.
    Seven([B; 16]),
}

/// Filters across an edge at sixteen places, whose four samples on each side are `v`, the
/// first eight as the first of `sides` says and the others as the second, with filters that
/// reach `REACH` at most ([`Side::reach`]). `far` gives the four samples next to those on
/// each side, `p7` to `p4` and `q4` to `q7`, if they are needed.
#[inline(always)]
pub(crate) fn filter<B: Bytes, const REACH: u8>(
    has: B::Has,
    v: [B; 8],
    [a, b]: [Side<'_>; 2],
    far: impl FnOnce() -> [B; 8],
) -> Filtered<B> {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v;
    let one = B::splat(has, 1);
    // The masks of the filter mask process (8.8.5.1), all ones where a filter is for a place.
    let near = p1.apart(p0).most(q1.apart(q0));
    let steps = p3.apart(p2).most(p2.apart(p1));
    let steps = steps.most(q2.apart(q1)).most(q3.apart(q2)).most(near);
    let across = p0.apart(q0);
    let edge = across.plus_capped(across);
    let edge = edge.plus_capped(p1.apart(q1).halved());
    let past = steps.over(B::two(has, &a.k.limit, &b.k.limit));
    let past = past.or(edge.over(B::two(has, &a.k.blimit, &b.k.blimit)));
    let off = B::two(has, whole(a.reach == 0), whole(b.reach == 0));
    let inside = past.or(off).none();
    if !inside.any() {
        return Filtered::Same;
    }
    let calm = near.over(B::two(has, &a.k.thresh, &b.k.thresh)).none();
    if REACH == 1 {
        return Filtered::Two(narrow(has, [p1, p0, q0, q1], inside, calm));
    }
    let past = p2.apart(p0).most(q2.apart(q0));
    let past = past.most(p3.apart(p0)).most(q3.apart(q0)).most(near);
    let four = B::two(has, whole(a.reach < 2), whole(b.reach < 2));
    let flat = past.over(one).or(four).none().and(inside);
    let mut inner = [p1, p0, q0, q1];
    if flat.differing(inside).any() {
        inner = narrow(has, inner, inside, calm);
    }
    if !flat.any() {
        return Filtered::Two(inner);
    }
    let [e, f, g, h] = inner;
    let mut eight = [p3, p2, e, f, g, h, q2, q3];
    let mut flat2 = B::splat(has, 0);
    let mut all = [flat2; 16];
    if REACH > 2 {
        let [p7, p6, p5, p4, q4, q5, q6, q7] = far();
        all = [
            p7, p6, p5, p4, p3, p2, p1, p0, q0, q1, q2, q3, q4, q5, q6, q7,
        ];
        let p = p7.apart(p0).most(p6.apart(p0));
        let p = p.most(p5.apart(p0)).most(p4.apart(p0));
        let q = q7.apart(q0).most(q6.apart(q0));
        let q = q.most(q5.apart(q0)).most(q4.apart(q0));
        let eight = B::two(has, whole(a.reach < 3), whole(b.reach < 3));
        flat2 = p.most(q).over(one).or(eight).none().and(flat);
    }
    if REACH == 2 || flat2.differing(flat).any() {
        let [a, b, c, d, e, f] = wide8(has, v);
        eight[1] = a.pick(flat, eight[1]);
        eight[2] = b.pick(flat, eight[2]);
        eight[3] = c.pick(flat, eight[3]);
        eight[4] = d.pick(flat, eight[4]);
        eight[5] = e.pick(flat, eight[5]);
        eight[6] = f.pick(flat, eight[6]);
    }
    if REACH == 2 || !flat2.any() {
        return Filtered::Three(eight);
    }
    let [p7, p6, p5, p4, .., q4, q5, q6, q7] = all;
    let [a, b, c, d, e, f, g, h] = eight;
    let old = [p7, p6, p5, p4, a, b, c, d, e, f, g, h, q4, q5, q6, q7];
    Filtered::Seven(wide16(has, &all, flat2, &old))
}

/// Filters across an edge along a row, sixteen places from `place`, where the first `q0`
/// is.
#[inline(always)]
pub(super) fn along<B: Bytes, const REACH: u8>(
    has: B::Has,
    (data, stride): (&mut [u8], usize),
    place: usize,
    sides: [Side<'_>; 2],
) {
    if REACH < 3 {
        // The four rows above the edge and the four below it.
        let first = place.wrapping_sub(4 * stride);
        let Some(mut w) = Window::<16, 8>::new(data, first, stride) else {
            return;
        };
        let near = eight(|k| B::load(has, &w.row(k)));
        let filtered = filter::<B, REACH>(has, near, sides, || near);
        give_rows(&mut w, filtered);
    } else {
        let first = place.wrapping_sub(8 * stride);
        let Some(mut w) = Window::<16, 16>::new(data, first, stride) else {
            return;
        };
        let near = eight(|k| B::load(has, &w.row(4 + k)));
        let far = || eight(|k| B::load(has, &w.row(if k < 4 { k } else { 8 + k })));
        let filtered = filter::<B, REACH>(has, near, sides, far);
        give_rows(&mut w, filtered);
    }
}

/// What `of` makes of 0 to 7: written out, so that the compiler keeps lanes in registers.
#[inline(always)]
pub(super) fn eight<B>(of: impl Fn(usize) -> B) -> [B; 8] {
    [of(0), of(1), of(2), of(3), of(4), of(5), of(6), of(7)]
}

/// Writes what an edge's rows became over those of the window around it, the edge being in
/// the middle.
#[inline(always)]
fn give_rows<B: Bytes, const N: usize>(w: &mut Window<'_, 16, N>, filtered: Filtered<B>) {
    let q0 = N / 2;
    let mut write = |row: usize, lane: B| {
        let mut to = [0; 16];
        lane.store(&mut to);
        w.put(row, 0, to);
    };
    match filtered {
        Filtered::Same => {}
        Filtered::Two([p1, p0, a, b]) => {
            write(q0 - 2, p1);
            write(q0 - 1, p0);
            write(q0, a);
            write(q0 + 1, b);
        }
        Filtered::Three([_, p2, p1, p0, a, b, c, _]) => {
            write(q0 - 3, p2);
            write(q0 - 2, p1);
            write(q0 - 1, p0);
            write(q0, a);
            write(q0 + 1, b);
            write(q0 + 2, c);
        }
        Filtered::Seven([_, rows @ .., _]) => {
            for (k, lane) in rows.into_iter().enumerate() {
                write(1 + k, lane);
            }
        }
    }
}

/// Each of the first four lanes of `v` by turns with the one four after it.
#[inline(always)]
fn shuffled<B: Bytes>([a, b, c, d, e, f, g, h]: [B; 8]) -> [B; 8] {
    let (ae, bf, cg, dh) = (a.mixed(e), b.mixed(f), c.mixed(g), d.mixed(h));
    [ae[0], ae[1], bf[0], bf[1], cg[0], cg[1], dh[0], dh[1]]
}

/// Sixteen rows of eight samples as the eight columns: rows 8 apart by turns, then those 4,
/// 2 and 1 apart, after which a column has all sixteen in order.
#[inline(always)]
fn columns<B: Bytes>(has: B::Has, row: impl Fn(usize) -> [u8; 8]) -> [B; 8] {
    let zero = &[0; 8];
    let two = |i: usize| B::two(has, &row(i), zero).mixed(B::two(has, &row(i + 8), zero))[0];
    shuffled(shuffled(shuffled(eight(two))))
}

/// Writes the eight columns `v` as sixteen rows of eight samples from column `at` of `w` on.
#[inline(always)]
fn give<B: Bytes, const W: usize>(w: &mut Window<'_, W, 16>, at: usize, v: [B; 8]) {
    let [a, b, c, d, e, f, g, h] = shuffled(shuffled(shuffled(v)));
    let mut two = |k: usize, rows: B| {
        let (mut low, mut high) = ([0; 8], [0; 8]);
        rows.store_two(&mut low, &mut high);
        w.put(k, at, low);
        w.put(k + 1, at, high);
    };
    two(0, a);
    two(2, b);
    two(4, c);
    two(6, d);
    two(8, e);
    two(10, f);
    two(12, g);
    two(14, h);
}

/// Filters across an edge down a column, sixteen rows from the one of `place`, where the
/// first `q0` is.
#[inline(always)]
pub(super) fn beside<B: Bytes, const REACH: u8>(
    has: B::Has,
    (data, stride): (&mut [u8], usize),
    place: usize,
    sides: [Side<'_>; 2],
) {
    if REACH < 3 {
        let Some(mut w) = Window::<8, 16>::new(data, place.wrapping_sub(4), stride) else {
            return;
        };
        let near = columns::<B>(has, |line| w.row(line));
        let filtered = filter::<B, REACH>(has, near, sides, || near);
        give_columns(&mut w, filtered);
    } else {
        let Some(mut w) = Window::<16, 16>::new(data, place.wrapping_sub(8), stride) else {
            return;
        };
        let part = |line: usize, at: usize| -> [u8; 8] {
            let row = w.row(line);
            row.get(at..)
                .and_then(|r| r.first_chunk())
                .copied()
                .unwrap_or_default()
        };
        let near = columns::<B>(has, |line| part(line, 4));
        let far = || {
            // The eight samples before the edge and the eight after it, of which the four
            // furthest of each are wanted.
            let p = columns::<B>(has, |line| part(line, 0));
            let q = columns::<B>(has, |line| part(line, 8));
            [p[0], p[1], p[2], p[3], q[4], q[5], q[6], q[7]]
        };
        let filtered = filter::<B, REACH>(has, near, sides, far);
        give_columns(&mut w, filtered);
    }
}

/// Writes what an edge's columns became over those of the window around it, the edge being in
/// the middle.
#[inline(always)]
fn give_columns<B: Bytes, const W: usize>(w: &mut Window<'_, W, 16>, filtered: Filtered<B>) {
    let q0 = W / 2;
    match filtered {
        Filtered::Same => {}
        Filtered::Two([a, b, c, d]) => {
            let (ac, bd) = (a.mixed(c), b.mixed(d));
            let (low, high) = (ac[0].mixed(bd[0]), ac[1].mixed(bd[1]));
            let mut four = |k: usize, rows: B| {
                let [a, b, c, d] = rows.fours();
                w.put(k, q0 - 2, a);
                w.put(k + 1, q0 - 2, b);
                w.put(k + 2, q0 - 2, c);
                w.put(k + 3, q0 - 2, d);
            };
            four(0, low[0]);
            four(4, low[1]);
            four(8, high[0]);
            four(12, high[1]);
        }
        Filtered::Three(v) => give(w, q0 - 4, v),
        Filtered::Seven([a, b, c, d, e, f, g, h, q @ ..]) => {
            give(w, 0, [a, b, c, d, e, f, g, h]);
            give(w, q0, q);
        }
    }
}

#[cfg(test)]
mod tests;
