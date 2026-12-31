//! The kernels of interpolation, written once over the instructions [`ops`](super::ops) names.

use super::ops::*;
use super::window::Window;
use super::{Part, Place, Source};

/// The bicubic filter at a shift of 1, 2 or 3 quarters: the weights of the two samples around and,
/// taken off, those of the outer two; and how far their sum is shifted.
const TAPS: [([i16; 2], [i16; 2], i16); 4] = [
    ([0, 0], [0, 0], 0),
    ([53, 18], [4, 3], 6),
    ([9, 9], [1, 1], 4),
    ([18, 53], [3, 4], 6),
];

/// A filter's weights for bytes.
#[derive(Clone, Copy)]
struct Taps {
    near: Pair,
    far: Pair,
}

/// The filter at a shift of `part` quarters.
#[inline]
fn taps(part: usize) -> ([i16; 2], [i16; 2], i16) {
    TAPS.get(part).copied().unwrap_or(TAPS[0])
}

/// The `L` bytes, 16 or 8, of row `i` from its byte `at` on; zeros after eight.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn some<const L: usize, const N: usize>(from: &Window<&[u8], N>, i: usize, at: usize) -> V {
    if at == 0 {
        from.fetch_ahead(i);
    }
    if L == 16 {
        load(from.part(i, at))
    } else {
        load8(from.part(i, at))
    }
}

/// The sums of four vectors' bytes weighed, `round` added: of the first eight, and of the last
/// eight if `WIDE`.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn sums<const WIDE: bool>([a, b, c, d]: [V; 4], k: &Taps, round: W) -> [W; 2] {
    // At most 71 * 255 and at least -7 * 255.
    let low = plus(minus(weighed(b, c, k.near), weighed(a, d, k.far)), round);
    if !WIDE {
        return [low, low];
    }
    let high = minus(weighed_high(b, c, k.near), weighed_high(a, d, k.far));
    [low, plus(high, round)]
}

/// Writes `h` rows of `$w` samples, 16 or 8, each given by `row`.
macro_rules! rows {
    ($out:expr, $h:expr, $w:ident, |$y:ident| $row:expr) => {
        let Some(mut to) = Window::<_, $w>::new($out.data, $out.at, $out.pitch, $h) else {
            return;
        };
        for $y in 0..$h {
            let v: V = $row;
            if $w == 16 {
                to.put($y, 0, bytes16(v));
            } else {
                to.put($y, 0, bytes8(v));
            }
        }
    };
}

/// [`super::bicubic`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn bicubic(src: Source<'_>, part: Part, out: Place<'_>) {
    match (part.size.0, part.fx, part.fy) {
        (16, _, 0) => across::<true, 16, 19>(src, part, out),
        (_, _, 0) => across::<false, 8, 11>(src, part, out),
        (16, 0, _) => down::<true, 16>(src, part, out),
        (_, 0, _) => down::<false, 8>(src, part, out),
        (16, ..) => both::<true, 16, 19>(src, part, out),
        _ => both::<false, 8, 11>(src, part, out),
    }
}

/// Between samples of a row.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn across<const WIDE: bool, const L: usize, const N: usize>(
    src: Source<'_>,
    p: Part,
    out: Place<'_>,
) {
    let h = p.size.1;
    let first = src.at.wrapping_sub(1);
    let Some(from) = Window::<&[u8], N>::over(src.data, first, src.stride, h) else {
        return;
    };
    let ([n0, n1], [f0, f1], by) = taps(p.fx);
    let k = Taps {
        near: pair(n0, n1),
        far: pair(f0, f1),
    };
    let round = words((1 << (by - 1)) - p.rnd);
    let by = shift(by);
    rows!(out, h, L, |y| {
        let four = [
            some::<L, N>(&from, y, 0),
            some::<L, N>(&from, y, 1),
            some::<L, N>(&from, y, 2),
            some::<L, N>(&from, y, 3),
        ];
        let [low, high] = sums::<WIDE>(four, &k, round);
        held(shifted_by(low, by), shifted_by(high, by))
    });
}

/// Between samples of a column.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn down<const WIDE: bool, const L: usize>(src: Source<'_>, p: Part, out: Place<'_>) {
    let h = p.size.1;
    let first = src.at.wrapping_sub(src.stride);
    let Some(from) = Window::<&[u8], L>::over(src.data, first, src.stride, h + 3) else {
        return;
    };
    let ([n0, n1], [f0, f1], by) = taps(p.fy);
    let k = Taps {
        near: pair(n0, n1),
        far: pair(f0, f1),
    };
    let round = words((1 << (by - 1)) - (1 - p.rnd));
    let by = shift(by);
    let mut four = [
        some::<L, L>(&from, 0, 0),
        some::<L, L>(&from, 0, 0),
        some::<L, L>(&from, 1, 0),
        some::<L, L>(&from, 2, 0),
    ];
    rows!(out, h, L, |y| {
        four = [four[1], four[2], four[3], some::<L, L>(&from, y + 3, 0)];
        let [low, high] = sums::<WIDE>(four, &k, round);
        held(shifted_by(low, by), shifted_by(high, by))
    });
}

/// Between both: down first, kept unclipped, then across.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn both<const WIDE: bool, const L: usize, const N: usize>(
    src: Source<'_>,
    p: Part,
    out: Place<'_>,
) {
    let h = p.size.1;
    let first = src.at.wrapping_sub(src.stride).wrapping_sub(1);
    let Some(from) = Window::<&[u8], N>::over(src.data, first, src.stride, h + 3) else {
        return;
    };
    let ([n0, n1], [f0, f1], vs) = taps(p.fy);
    let k = Taps {
        near: pair(n0, n1),
        far: pair(f0, f1),
    };
    let ([n0, n1], [f0, f1], hs) = taps(p.fx);
    let by = hs + vs - 7;
    // What the filter down gives is kept with this much taken off, so that the filter across,
    // whose weights add up to 64 or 16, stays within 16 bits (at most 78 or 20 times 320 or
    // 1280 either way) and gives its samples with 128 taken off.
    let middle: i16 = if hs == 6 { 256 } else { 1024 };
    let round = words((1 << (by - 1)) - 1 + p.rnd - (middle << by));
    let by = shift(by);
    let last_round = words(64 - p.rnd);
    let turn = |low: W, next: W| {
        let (a, b) = (low, from_byte::<2>(low, next));
        let (c, d) = (from_byte::<4>(low, next), from_byte::<6>(low, next));
        let near = plus(times(b, n0), times(c, n1));
        let far = plus(times(a, f0), times(d, f1));
        shifted::<7>(plus(minus(near, far), last_round))
    };
    // Each row's bytes, and its last eight: three more than the block has.
    let end = N - 8;
    let line = |i: usize| {
        let ends = load8(from.part(i, end));
        (some::<L, N>(&from, i, 0), ends)
    };
    let mut lines = [line(0), line(0), line(1), line(2)];
    rows!(out, h, L, |y| {
        lines = [lines[1], lines[2], lines[3], line(y + 3)];
        let [low, high] = sums::<WIDE>(lines.map(|l| l.0), &k, round);
        let ends = sums::<false>(lines.map(|l| l.1), &k, round)[0];
        let (low, high) = (shifted_by(low, by), shifted_by(high, by));
        let ends = from_byte::<10>(shifted_by(ends, by), words(0));
        if WIDE {
            held_around(turn(low, high), turn(high, ends))
        } else {
            let row = turn(low, ends);
            held_around(row, row)
        }
    });
}

/// [`super::bilinear`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn bilinear(src: Source<'_>, part: Part, out: Place<'_>) {
    match (part.size.0, part.fx, part.fy) {
        (16, _, 0) => two::<16, 17>(src, (1, 0), part, out),
        (16, 0, _) => two::<16, 16>(src, (0, 1), part, out),
        (16, ..) => four::<16, 17>(src, part, out),
        (_, _, 0) => two::<8, 9>(src, (1, 0), part, out),
        (_, 0, _) => two::<8, 8>(src, (0, 1), part, out),
        _ => four::<8, 9>(src, part, out),
    }
}

/// Weighs each sample with the one `beside` it: to its right or below.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn two<const L: usize, const N: usize>(
    src: Source<'_>,
    (right, down): (usize, usize),
    p: Part,
    out: Place<'_>,
) {
    let h = p.size.1;
    let Some(from) = Window::<&[u8], N>::over(src.data, src.at, src.stride, h + down) else {
        return;
    };
    // One of the two shifts is 0.
    let far = 4 * (p.fx + p.fy) as i16;
    let k = pair(16 - far, far);
    let round = words(8 - p.rnd);
    rows!(out, h, L, |y| {
        let (a, b) = (
            some::<L, N>(&from, y, 0),
            some::<L, N>(&from, y + down, right),
        );
        let low = shifted::<4>(plus(weighed(a, b, k), round));
        if L == 16 {
            held(low, shifted::<4>(plus(weighed_high(a, b, k), round)))
        } else {
            held(low, low)
        }
    });
}

/// Weighs each sample with the one to its right and the two below.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn four<const L: usize, const N: usize>(src: Source<'_>, p: Part, out: Place<'_>) {
    let h = p.size.1;
    let Some(from) = Window::<&[u8], N>::over(src.data, src.at, src.stride, h + 1) else {
        return;
    };
    let (fx, fy) = (p.fx as i16, p.fy as i16);
    let top = pair((4 - fx) * (4 - fy), fx * (4 - fy));
    let bottom = pair((4 - fx) * fy, fx * fy);
    let round = words(8 - p.rnd);
    let line = |i: usize| [some::<L, N>(&from, i, 0), some::<L, N>(&from, i, 1)];
    let mut under = line(0);
    rows!(out, h, L, |y| {
        let [a, b] = under;
        under = line(y + 1);
        let [c, d] = under;
        let low = plus(weighed(a, b, top), weighed(c, d, bottom));
        let low = shifted::<4>(plus(low, round));
        if L == 16 {
            let high = plus(weighed_high(a, b, top), weighed_high(c, d, bottom));
            held(low, shifted::<4>(plus(high, round)))
        } else {
            held(low, low)
        }
    });
}

/// [`super::bilinear_pair`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn bilinear_pair(srcs: [Source<'_>; 2], part: Part, outs: [Place<'_>; 2]) {
    if part.size.0 == 8 {
        pair_of::<8, 9>(srcs, part, outs);
    } else {
        pair_of::<4, 5>(srcs, part, outs);
    }
}

/// The `L` bytes, 8 or 4, of row `i` of each window from its byte `at` on, one after the other.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn beside<const L: usize, const N: usize>(
    [a, b]: &[Window<&[u8], N>; 2],
    i: usize,
    at: usize,
) -> V {
    if at == 0 {
        a.fetch_ahead(i);
        b.fetch_ahead(i);
    }
    if L == 8 {
        return load_two(a.part(i, at), b.part(i, at));
    }
    let ([a, b, c, d], [e, f, g, h]) = (a.part(i, at), b.part(i, at));
    load8([a, b, c, d, e, f, g, h])
}

/// Weighs each sample of two blocks with the one to its right and the two below.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn pair_of<const L: usize, const N: usize>(
    [a, b]: [Source<'_>; 2],
    p: Part,
    [to_a, to_b]: [Place<'_>; 2],
) {
    let h = p.size.1;
    let (Some(a), Some(b)) = (
        Window::<&[u8], N>::over(a.data, a.at, a.stride, h + 1),
        Window::<&[u8], N>::over(b.data, b.at, b.stride, h + 1),
    ) else {
        return;
    };
    let (Some(mut to_a), Some(mut to_b)) = (
        Window::<_, L>::new(to_a.data, to_a.at, to_a.pitch, h),
        Window::<_, L>::new(to_b.data, to_b.at, to_b.pitch, h),
    ) else {
        return;
    };
    let from = [a, b];
    let (fx, fy) = (p.fx as i16, p.fy as i16);
    let top = pair((4 - fx) * (4 - fy), fx * (4 - fy));
    let bottom = pair((4 - fx) * fy, fx * fy);
    let round = words(8 - p.rnd);
    let line = |i: usize| [beside::<L, N>(&from, i, 0), beside::<L, N>(&from, i, 1)];
    let mut under = line(0);
    for y in 0..h {
        let [a, b] = under;
        under = line(y + 1);
        let [c, d] = under;
        let low = plus(weighed(a, b, top), weighed(c, d, bottom));
        let low = shifted::<4>(plus(low, round));
        if L == 8 {
            let high = plus(weighed_high(a, b, top), weighed_high(c, d, bottom));
            let both = held(low, shifted::<4>(plus(high, round)));
            to_a.put(y, 0, bytes8(both));
            to_b.put(y, 0, bytes8_high(both));
        } else {
            let [a, b, c, d, e, f, g, h] = bytes8(held(low, low));
            to_a.put(y, 0, [a, b, c, d]);
            to_b.put(y, 0, [e, f, g, h]);
        }
    }
}

/// [`super::average`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn average(to: Place<'_>, from: Source<'_>, (w, h): (usize, usize)) {
    if w == 16 {
        average_of::<16>(to, from, h);
    } else {
        average_of::<8>(to, from, h);
    }
}

/// Averages of rows of `L` samples, 16 or 8.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn average_of<const L: usize>(to: Place<'_>, from: Source<'_>, h: usize) {
    let Some(from) = Window::<&[u8], L>::over(from.data, from.at, from.stride, h) else {
        return;
    };
    let Some(mut to) = Window::<_, L>::new(to.data, to.at, to.pitch, h) else {
        return;
    };
    for y in 0..h {
        if L == 16 {
            to.put(
                y,
                0,
                bytes16(averages(load(to.part(y, 0)), load(from.part(y, 0)))),
            );
        } else {
            to.put(
                y,
                0,
                bytes8(averages(load8(to.part(y, 0)), load8(from.part(y, 0)))),
            );
        }
    }
}
