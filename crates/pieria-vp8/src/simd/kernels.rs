//! The kernels, written once over the instructions [`ops`](super::ops) names.

use super::ops::*;
use super::window::Window;
use super::{Block, EdgeLimits};

/// A filter's six weights: the two nearest the sample less those beside them, and the outermost, which
/// the filters at odd eighths have as 0.
#[derive(Clone, Copy)]
struct Taps {
    near: Pair,
    far: Pair,
    ends: Pair,
    six: bool,
}

#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn taps([t0, t1, t2, t3, t4, t5]: &[i16; 6]) -> Taps {
    Taps {
        near: pair::<true>(*t2, -t1),
        far: pair::<true>(*t3, -t4),
        ends: pair::<false>(*t0, *t5),
        six: *t0 != 0,
    }
}

/// Sixteen samples, or eight if not `WIDE`, each between those of six vectors, the third and fourth
/// nearest it.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn between<const WIDE: bool>([a, b, c, d, e, f]: [V; 6], k: &Taps) -> V {
    // Each sum of two fits 16 bits, and so does all but the last added; that one may go past them
    // only where the sample is past 255 anyway.
    let mut low = plus(weighed::<true>(c, b, k.near), words(64));
    if k.six {
        low = plus(low, weighed::<false>(a, f, k.ends));
    }
    low = plus_held(low, weighed::<true>(d, e, k.far));
    if !WIDE {
        return scaled_down([low, low]);
    }
    let mut high = plus(weighed_high::<true>(c, b, k.near), words(64));
    if k.six {
        high = plus(high, weighed_high::<false>(a, f, k.ends));
    }
    scaled_down([low, plus_held(high, weighed_high::<true>(d, e, k.far))])
}

/// The bytes of row `i` from its byte `at` on: sixteen, or eight if not `WIDE`.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn part<const WIDE: bool, const N: usize>(from: &Window<&[u8], N>, i: usize, at: usize) -> V {
    if WIDE {
        load(from.part(i, at))
    } else {
        load8(from.part(i, at))
    }
}

/// [`super::interpolate`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn interpolate(block: Block<'_>, ways: [bool; 2]) {
    let way = way(&block, ways);
    let from = (block.src, block.at, block.stride);
    let (to, at, stride, h) = (block.to, block.to_at, block.to_stride, way.lines);
    match block.size[0] {
        16 => {
            if let Some(mut to) = Window::<_, 16>::new(to, at, stride, h) {
                one::<true, 21, 16>(from, &way, |y, row| to.put(y, 0, bytes16(row)));
            }
        }
        8 => {
            if let Some(mut to) = Window::<_, 8>::new(to, at, stride, h) {
                one::<false, 13, 8>(from, &way, |y, row| to.put(y, 0, bytes8(row)));
            }
        }
        _ => {
            if let Some(mut to) = Window::<_, 4>::new(to, at, stride, h) {
                one::<false, 13, 8>(from, &way, |y, row| to.put(y, 0, bytes4(row)));
            }
        }
    }
}

/// [`super::interpolate_two`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn interpolate_two([a, b]: [Block<'_>; 2], ways: [bool; 2]) {
    let way = way(&a, ways);
    let from = [(a.src, a.at, a.stride), (b.src, b.at, b.stride)];
    let h = way.lines;
    if a.size[0] == 8 {
        let to = Window::<_, 8>::new(a.to, a.to_at, a.to_stride, h);
        let and = Window::<_, 8>::new(b.to, b.to_at, b.to_stride, h);
        if let (Some(mut a), Some(mut b)) = (to, and) {
            two(from, &way, |y, row| {
                a.put(y, 0, bytes8(row));
                b.put(y, 0, bytes8_high(row));
            });
        }
    } else {
        let to = Window::<_, 4>::new(a.to, a.to_at, a.to_stride, h);
        let and = Window::<_, 4>::new(b.to, b.to_at, b.to_stride, h);
        if let (Some(mut a), Some(mut b)) = (to, and) {
            two(from, &way, |y, row| {
                let [first, _, second, _] = fours(row);
                a.put(y, 0, first);
                b.put(y, 0, second);
            });
        }
    }
}

/// The filters a block goes through, and the rows of its source they read.
struct Way {
    across: Option<Taps>,
    down: Option<Taps>,
    /// The rows of the block.
    lines: usize,
    /// How many rows before the block's first are read, and how many in all: two before and three after,
    /// or one and two where the outermost weigh nothing.
    over: usize,
    count: usize,
}

#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn way(block: &Block<'_>, [across, down]: [bool; 2]) -> Way {
    let lines = block.size[1];
    let outer = usize::from(block.down[0] != 0);
    let (over, more) = if down {
        (1 + outer, 3 + 2 * outer)
    } else {
        (0, 0)
    };
    Way {
        across: across.then(|| taps(block.across)),
        down: down.then(|| taps(block.down)),
        lines,
        over,
        count: lines + more,
    }
}

/// Hands each row of a block to `put`, more than 8 samples wide if `WIDE`. `M` are read of each line of
/// the source, a plane with the block's first sample and its stride, and `N` with those the filter
/// across needs.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn one<const WIDE: bool, const N: usize, const M: usize>(
    (plane, at, stride): (&[u8], usize, usize),
    way: &Way,
    put: impl FnMut(usize, V),
) {
    let at = at.wrapping_sub(way.over * stride);
    if way.across.is_some() {
        if let Some(from) = Window::<_, N>::over(plane, at.wrapping_sub(2), stride, way.count) {
            filtered::<WIDE>(
                way,
                |i, x| {
                    if x == 0 {
                        from.fetch_ahead(i);
                    }
                    part::<WIDE, N>(&from, i, x)
                },
                put,
            );
        }
    } else if let Some(from) = Window::<_, M>::over(plane, at, stride, way.count) {
        filtered::<WIDE>(
            way,
            |i, _| {
                from.fetch_ahead(i);
                part::<WIDE, M>(&from, i, 0)
            },
            put,
        );
    }
}

/// [`one`] of two blocks at most 8 samples wide at once, the second's in the last eight samples.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn two([a, b]: [(&[u8], usize, usize); 2], way: &Way, put: impl FnMut(usize, V)) {
    if way.across.is_some() {
        let from = [a, b].map(|(plane, at, stride)| {
            let at = at.wrapping_sub(way.over * stride + 2);
            Window::<_, 13>::over(plane, at, stride, way.count)
        });
        if let [Some(a), Some(b)] = from {
            filtered::<true>(
                way,
                |i, x| {
                    if x == 0 {
                        a.fetch_ahead(i);
                        b.fetch_ahead(i);
                    }
                    load_two(a.part(i, x), b.part(i, x))
                },
                put,
            );
        }
    } else {
        let from = [a, b].map(|(plane, at, stride)| {
            let at = at.wrapping_sub(way.over * stride);
            Window::<_, 8>::over(plane, at, stride, way.count)
        });
        if let [Some(a), Some(b)] = from {
            filtered::<true>(
                way,
                |i, _| {
                    a.fetch_ahead(i);
                    b.fetch_ahead(i);
                    load_two(a.row(i), b.row(i))
                },
                put,
            );
        }
    }
}

/// The filters across and down over the rows whose samples `from` gives, by the row and how far along it
/// they begin: each row of the block goes to `put` as it is made.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn filtered<const WIDE: bool>(
    way: &Way,
    from: impl Fn(usize, usize) -> V,
    mut put: impl FnMut(usize, V),
) {
    let row = |i: usize| match &way.across {
        Some(k) => {
            let six = [
                from(i, 0),
                from(i, 1),
                from(i, 2),
                from(i, 3),
                from(i, 4),
                from(i, 5),
            ];
            between::<WIDE>(six, k)
        }
        None => from(i, 0),
    };
    // How many rows are read before the block's first can be made.
    let lead = way.count - way.lines;
    // The rows a filter reads are kept from one to the next.
    let [mut a, mut b, mut c, mut d, mut e] = [splat(0); 5];
    for i in 0..way.count {
        let f = row(i);
        if let Some(y) = i.checked_sub(lead) {
            let made = match &way.down {
                None => f,
                Some(k) if k.six => between::<WIDE>([a, b, c, d, e, f], k),
                Some(k) => between::<WIDE>([c, c, d, e, f, f], k),
            };
            put(y, made);
        }
        (a, b, c, d, e) = (b, c, d, e, f);
    }
}

/// Whether the samples around an edge are filtered: all ones where they are.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn close([p1, p0, q0, q1]: [V; 4], limit: u8) -> V {
    let step = apart(p0, q0);
    let sum = plus_capped(plus_capped(step, step), halved(apart(p1, q1)));
    at_most(sum, splat(limit))
}

/// `base` and three times the difference of `q0` and `p0`, held to a signed byte.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn leaned(base: V, p0: V, q0: V) -> V {
    // Held after each addition, which gives the same: the three go the same way.
    let step = signed_minus(q0, p0);
    signed_plus(signed_plus(signed_plus(base, step), step), step)
}

/// The two samples at an edge brought closer by `a`, and by how much the one after it changed.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn closer(p0: V, q0: V, a: V) -> [V; 3] {
    let down = signed_eighth(signed_plus(a, splat(4)));
    let up = signed_eighth(signed_plus(a, splat(3)));
    [signed_plus(p0, up), signed_minus(q0, down), down]
}

/// The simple filter across sixteen places of an edge, or nothing where it changes none.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn simple([p1, p0, q0, q1]: [V; 4], limit: u8) -> Option<[V; 2]> {
    let mask = close([p1, p0, q0, q1], limit);
    if !any(mask) {
        return None;
    }
    let (p1, p0, q0, q1) = (turned(p1), turned(p0), turned(q0), turned(q1));
    let a = and(leaned(signed_minus(p1, q1), p0, q0), mask);
    let [p0, q0, _] = closer(p0, q0, a);
    Some([turned(p0), turned(q0)])
}

/// The normal filter across sixteen places of an edge, or nothing where it changes none.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn normal([p3, p2, p1, p0, q0, q1, q2, q3]: [V; 8], k: &EdgeLimits) -> Option<[V; 8]> {
    let inner = most(apart(p1, p0), apart(q1, q0));
    let outer = most(
        most(apart(p3, p2), apart(p2, p1)),
        most(apart(q3, q2), apart(q2, q1)),
    );
    let even = at_most(most(inner, outer), splat(k.interior));
    let mask = and(even, close([p1, p0, q0, q1], k.limit));
    if !any(mask) {
        return None;
    }
    let calm = at_most(inner, splat(k.variance));
    let (s1, s0, t0, t1) = (turned(p1), turned(p0), turned(q0), turned(q1));
    let ends = signed_minus(s1, t1);
    if !k.between_mbs {
        // The outer two count only where the variance is high, and change only where it isn't.
        let a = and(leaned(without(ends, calm), s0, t0), mask);
        let [s0, t0, a] = closer(s0, t0, a);
        let a = and(signed_half_up(a), calm);
        let (s1, t1) = (signed_plus(s1, a), signed_minus(t1, a));
        return Some([
            p3,
            p2,
            turned(s1),
            turned(s0),
            turned(t0),
            turned(t1),
            q2,
            q3,
        ]);
    }
    let w = and(leaned(ends, s0, t0), mask);
    let [s0, t0, _] = closer(s0, t0, without(w, calm));
    // Where the variance isn't high, 27, 18 and 9 128ths of the change, the nearer the more.
    let [low, high] = widened(and(w, calm));
    let (low, high) = (times(low, 9), times(high, 9));
    let (l, h) = (plus(low, words(63)), plus(high, words(63)));
    let c = narrowed([shifted_7(l), shifted_7(h)]);
    let (l, h) = (plus(l, low), plus(h, high));
    let b = narrowed([shifted_7(l), shifted_7(h)]);
    let a = narrowed([shifted_7(plus(l, low)), shifted_7(plus(h, high))]);
    Some([
        p3,
        turned(signed_plus(turned(p2), c)),
        turned(signed_plus(s1, b)),
        turned(signed_plus(s0, a)),
        turned(signed_minus(t0, a)),
        turned(signed_minus(t1, b)),
        turned(signed_minus(turned(q2), c)),
        q3,
    ])
}

/// The vectors of the first half by turns with those of the second. Of eight rows of two parts, eight
/// bytes each, four rounds make the eight columns, a place of one part after its like of the other;
/// three more give the rows back.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn shuffled([a, b, c, d, e, f, g, h]: [V; 8]) -> [V; 8] {
    let [r0, r1] = mixed(a, e);
    let [r2, r3] = mixed(b, f);
    let [r4, r5] = mixed(c, g);
    let [r6, r7] = mixed(d, h);
    [r0, r1, r2, r3, r4, r5, r6, r7]
}

/// The eight columns around an upright edge: eight lines of each of two parts.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn columns(a: &Window<&mut [u8], 8>, b: &Window<&mut [u8], 8>) -> [V; 8] {
    let mut rows = [splat(0); 8];
    for (i, row) in rows.iter_mut().enumerate() {
        *row = load_two(a.part(i, 0), b.part(i, 0));
    }
    shuffled(shuffled(shuffled(shuffled(rows))))
}

/// Writes the middle four of [`columns`] back.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn put_middle([a, b]: &mut [Window<&mut [u8], 8>; 2], [p1, p0, q0, q1]: [V; 4]) {
    let [left, left_high] = mixed(p1, p0);
    let [right, right_high] = mixed(q0, q1);
    let [r0, r1] = mixed_pairs(left, right);
    let [r2, r3] = mixed_pairs(left_high, right_high);
    for (i, v) in [r0, r1, r2, r3].into_iter().enumerate() {
        // The places of the two parts are by turns.
        let [a0, b0, a1, b1] = fours(v);
        a.put(2 * i, 2, a0);
        b.put(2 * i, 2, b0);
        a.put(2 * i + 1, 2, a1);
        b.put(2 * i + 1, 2, b1);
    }
}

/// The eight lines of each of two `parts` around the upright edge at `ats`.
#[inline(always)]
fn around(
    [a, b]: [&mut [u8]; 2],
    [at_a, at_b]: [usize; 2],
    stride: usize,
) -> Option<[Window<&mut [u8], 8>; 2]> {
    let a = Window::new(a, at_a.wrapping_sub(4), stride, 8)?;
    let b = Window::new(b, at_b.wrapping_sub(4), stride, 8)?;
    Some([a, b])
}

/// The normal filter along an upright edge, eight lines in each of two `parts`, `ats` being the first
/// sample after the edge in each.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn upright(parts: [&mut [u8]; 2], ats: [usize; 2], stride: usize, k: &EdgeLimits) {
    let Some(mut parts) = around(parts, ats, stride) else {
        return;
    };
    let [a, b] = &mut parts;
    let Some(changed) = normal(columns(a, b), k) else {
        return;
    };
    if k.between_mbs {
        let rows = shuffled(shuffled(shuffled(changed)));
        for (i, v) in rows.into_iter().enumerate() {
            a.put(i, 0, bytes8(v));
            b.put(i, 0, bytes8_high(v));
        }
    } else {
        let [_, _, p1, p0, q0, q1, _, _] = changed;
        put_middle(&mut parts, [p1, p0, q0, q1]);
    }
}

/// The same for the simple filter.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn simple_upright(parts: [&mut [u8]; 2], ats: [usize; 2], stride: usize, limit: u8) {
    let Some(mut parts) = around(parts, ats, stride) else {
        return;
    };
    let [a, b] = &parts;
    let [_, _, p1, p0, q0, q1, _, _] = columns(a, b);
    if let Some([p0, q0]) = simple([p1, p0, q0, q1], limit) {
        put_middle(&mut parts, [p1, p0, q0, q1]);
    }
}

/// The simple filter along a level edge.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn simple_level(plane: &mut [u8], at: usize, stride: usize, limit: u8) {
    let window = Window::<_, 16>::new(plane, at.wrapping_sub(2 * stride), stride, 4);
    let Some(mut window) = window else { return };
    let four = [
        load(window.row(0)),
        load(window.row(1)),
        load(window.row(2)),
        load(window.row(3)),
    ];
    if let Some([p0, q0]) = simple(four, limit) {
        window.put(1, 0, bytes16(p0));
        window.put(2, 0, bytes16(q0));
    }
}

/// The normal filter along a level edge of the luma, 16 samples long.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn level_16(plane: &mut [u8], at: usize, stride: usize, k: &EdgeLimits) {
    let window = Window::<_, 16>::new(plane, at.wrapping_sub(4 * stride), stride, 8);
    let Some(mut window) = window else { return };
    let mut eight = [splat(0); 8];
    for (i, v) in eight.iter_mut().enumerate() {
        *v = load(window.row(i));
    }
    let Some([_, p2, p1, p0, q0, q1, q2, _]) = normal(eight, k) else {
        return;
    };
    window.put(2, 0, bytes16(p1));
    window.put(3, 0, bytes16(p0));
    window.put(4, 0, bytes16(q0));
    window.put(5, 0, bytes16(q1));
    if k.between_mbs {
        window.put(1, 0, bytes16(p2));
        window.put(6, 0, bytes16(q2));
    }
}

/// The same for the chroma, 8 samples of each plane.
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn level_8(planes: [&mut [u8]; 2], at: usize, stride: usize, k: &EdgeLimits) {
    let from = at.wrapping_sub(4 * stride);
    let [a, b] = planes.map(|plane| Window::<_, 8>::new(plane, from, stride, 8));
    let (Some(mut a), Some(mut b)) = (a, b) else {
        return;
    };
    let mut eight = [splat(0); 8];
    for (i, v) in eight.iter_mut().enumerate() {
        *v = load_two(a.row(i), b.row(i));
    }
    let Some(changed) = normal(eight, k) else {
        return;
    };
    for (i, v) in changed.into_iter().enumerate().skip(1).take(6) {
        a.put(i, 0, bytes8(v));
        b.put(i, 0, bytes8_high(v));
    }
}

/// Four rows of numbers transformed column by column (14.4).
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn transformed([a, b, c, d]: [W; 4]) -> [W; 4] {
    let (sum, difference) = (plus(a, c), minus(a, c));
    // The sine's factor is past 16 bits with a sign, by the number itself.
    let by_sin_b = plus(b, times_high(b, -30068));
    let by_sin_d = plus(d, times_high(d, -30068));
    let odd = minus(by_sin_b, plus(d, times_high(d, 20091)));
    let even = plus(plus(b, times_high(b, 20091)), by_sin_d);
    [
        plus(sum, even),
        plus(difference, odd),
        minus(difference, odd),
        minus(sum, even),
    ]
}

/// The rows of two blocks side by side turned into their columns.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn transposed([r0, r1, r2, r3]: [W; 4]) -> [W; 4] {
    let [a0, b0] = mixed_ones(r0, r1);
    let [a1, b1] = mixed_ones(r2, r3);
    let [a01, a23] = mixed_twos(a0, a1);
    let [b01, b23] = mixed_twos(b0, b1);
    let [c0, c1] = mixed_fours(a01, b01);
    let [c2, c3] = mixed_fours(a23, b23);
    [c0, c1, c2, c3]
}

/// The inverse transforms of two blocks, their rows side by side.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn residues(a: &[i16; 16], b: &[i16; 16]) -> [W; 4] {
    let mut rows = [words(0); 4];
    let from = a.as_chunks().0.iter().zip(b.as_chunks().0);
    for (row, (a, b)) in rows.iter_mut().zip(from) {
        *row = load_fours(a, b);
    }
    let [c0, c1, c2, c3] = transposed(transformed(rows));
    let [c0, c1, c2, c3] = transformed([plus(c0, words(4)), c1, c2, c3]);
    transposed([eighth(c0), eighth(c1), eighth(c2), eighth(c3)])
}

/// [`super::add_two`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add_two([a, b]: &[[i16; 16]; 2], plane: &mut [u8], at: usize, stride: usize) {
    if let Some(mut window) = Window::<_, 8>::new(plane, at, stride, 4) {
        for (i, row) in residues(a, b).into_iter().enumerate() {
            window.put(i, 0, bytes8(added(load8(window.row(i)), row)));
        }
    }
}

/// [`super::add_one`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add_one(block: &[i16; 16], plane: &mut [u8], at: usize, stride: usize) {
    if let Some(mut window) = Window::<_, 4>::new(plane, at, stride, 4) {
        for (i, row) in residues(block, &[0; 16]).into_iter().enumerate() {
            let [a, b, c, d] = window.row(i);
            let line = added(load8([a, b, c, d, 0, 0, 0, 0]), row);
            window.put(i, 0, bytes4(line));
        }
    }
}

/// What the blocks of whose coefficients only the first, `firsts`, aren't 0 add to a line of their
/// samples, and what they take off it.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn levels(firsts: &[i16; 4]) -> [V; 2] {
    let r = eighth(plus(load_fours(firsts, firsts), words(4)));
    // One of the two is 0. Each byte four times over.
    let (up, down) = (held(r), held(minus(words(0), r)));
    let ([up, _], [down, _]) = (mixed(up, up), mixed(down, down));
    let ([up, _], [down, _]) = (mixed(up, up), mixed(down, down));
    [up, down]
}

/// [`super::add_firsts_4`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add_firsts_4(firsts: &[i16; 4], plane: &mut [u8], at: usize, stride: usize) {
    if let Some(mut window) = Window::<_, 16>::new(plane, at, stride, 4) {
        let [up, down] = levels(firsts);
        for i in 0..4 {
            let line = plus_capped(load(window.row(i)), up);
            window.put(i, 0, bytes16(minus_capped(line, down)));
        }
    }
}

/// [`super::add_firsts_2`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn add_firsts_2([a, b]: &[i16; 2], plane: &mut [u8], at: usize, stride: usize) {
    if let Some(mut window) = Window::<_, 8>::new(plane, at, stride, 4) {
        let [up, down] = levels(&[*a, *b, 0, 0]);
        for i in 0..4 {
            let line = plus_capped(load8(window.row(i)), up);
            window.put(i, 0, bytes8(minus_capped(line, down)));
        }
    }
}
