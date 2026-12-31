//! The kernels of the loop filter, written once over the instructions [`ops`](super::ops) names:
//! two segments of four samples along an edge at once.

use super::ops::*;
use super::window::Band;

/// All ones for the samples of the segments bits 0 and 1 say.
const SEGMENTS: [[i16; 8]; 4] = [
    [0; 8],
    [-1, -1, -1, -1, 0, 0, 0, 0],
    [0, 0, 0, 0, -1, -1, -1, -1],
    [-1; 8],
];

/// `a0`, `a1` or `a2` of figure 82: `(2 * (a - d) - 5 * (b - c) + 4) >> 3`.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn slope(a: W, b: W, c: W, d: W) -> W {
    let step = minus(b, c);
    let half = minus(minus(a, d), plus(step, step));
    shifted::<3>(plus(minus(plus(half, half), step), words(4)))
}

/// What is taken off P4 and added to P5 (figures 82 and 83) of the segments `segments` says, for
/// the samples `p` across the edge: 0 where they stay.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn change([p1, p2, p3, p4, p5, p6, p7, p8]: [W; 8], pq: i16, segments: u8) -> W {
    let across = slope(p3, p4, p5, p6);
    let a0 = sizes(across);
    let a3 = least(sizes(slope(p1, p2, p3, p4)), sizes(slope(p5, p6, p7, p8)));
    let step = minus(p4, p5);
    let clip = shifted::<1>(sizes(step));
    let mut taken = and(above(words(pq), a0), above(a0, a3));
    taken = and(taken, above(clip, words(0)));
    // The third pair decides for its segment, whichever way its own step goes.
    taken = and(taken, thirds(taken));
    let wanted = SEGMENTS.get(usize::from(segments & 3)).unwrap_or(&[0; 8]);
    taken = and(taken, load_words(wanted));
    // The step goes against `a0`; where that is away from the clip's side it is 0.
    taken = and(taken, shifted::<15>(xor(across, step)));
    let less = minus(a0, a3);
    let five = plus(plus(less, less), plus(plus(less, less), less));
    let size = and(least(shifted::<3>(five), clip), taken);
    let sign = shifted::<15>(step);
    minus(xor(size, sign), sign)
}

/// Without the bits of `segments` (0 and 1) whose third pair of samples across the edge, in
/// `pairs`, differs by less than 2: a segment that one leaves as it is stays whole.
#[inline(always)]
fn stepped(segments: u8, pairs: [[u8; 2]; 2]) -> u8 {
    let [first, second] = pairs.map(|[a, b]| u8::from(a.abs_diff(b) >= 2));
    segments & (first | second << 1)
}

/// [`super::level`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn level(plane: &mut [u8], at: usize, pitch: usize, pq: i16, masks: &[u8]) {
    let first = at.wrapping_sub(4 * pitch);
    let Some(mut rows) = Band::new(plane, first, pitch, masks.len() * 8) else {
        return;
    };
    for (i, &segments) in masks.iter().enumerate() {
        if segments == 0 {
            continue;
        }
        let x = i * 8;
        let (over, under): ([u8; 8], [u8; 8]) = (rows.part(3, x), rows.part(4, x));
        let segments = stepped(segments, [[over[2], under[2]], [over[6], under[6]]]);
        if segments == 0 {
            continue;
        }
        let p = [
            wide(load8(rows.part(0, x))),
            wide(load8(rows.part(1, x))),
            wide(load8(rows.part(2, x))),
            wide(load8(over)),
            wide(load8(under)),
            wide(load8(rows.part(5, x))),
            wide(load8(rows.part(6, x))),
            wide(load8(rows.part(7, x))),
        ];
        let d = change(p, pq, segments);
        let both = held(minus(p[3], d), plus(p[4], d));
        rows.put(3, x, bytes8(both));
        rows.put(4, x, bytes8_high(both));
    }
}

/// [`super::uprights`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn uprights(
    plane: &mut [u8],
    at: usize,
    (step, pitch): (usize, usize),
    fields: bool,
    pq: i16,
    masks: &[u8],
) {
    // From the first edge filtered to the last: one before or after them may lie at a line's end,
    // without four samples on both sides.
    let wanted = |m: &u8| *m != 0;
    let (Some(start), Some(last)) = (
        masks.iter().position(wanted),
        masks.iter().rposition(wanted),
    ) else {
        return;
    };
    let masks = masks.get(start..=last).unwrap_or_default();
    let (first, width) = (at + start * step, masks.len() * step + 8 - step);
    let Some(mut rows) = Band::new(plane, first.wrapping_sub(4), pitch, width) else {
        return;
    };
    // The first segment's four lines, then the second's.
    let lines = if fields {
        [0, 2, 4, 6, 1, 3, 5, 7]
    } else {
        [0, 1, 2, 3, 4, 5, 6, 7]
    };
    for (i, &segments) in masks.iter().enumerate() {
        if segments != 0 {
            upright(&mut rows, i * step, lines, pq, segments);
        }
    }
}

/// Filters across the upright edge in the middle of the eight samples from `x` of `rows`: its
/// segments' lines are the first and the last four of `lines`.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn upright(rows: &mut Band<'_>, x: usize, lines: [usize; 8], pq: i16, segments: u8) {
    let [a0, a1, a2, a3, b0, b1, b2, b3] = lines;
    let segments = stepped(segments, [rows.part(a2, x + 3), rows.part(b2, x + 3)]);
    if segments == 0 {
        return;
    }
    let pairs = [
        load_two(rows.part(a0, x), rows.part(b0, x)),
        load_two(rows.part(a1, x), rows.part(b1, x)),
        load_two(rows.part(a2, x), rows.part(b2, x)),
        load_two(rows.part(a3, x), rows.part(b3, x)),
    ];
    // The lines turned: vectors of each sample across the edge, the first segment's four first.
    let [l0, l1] = [mixed(pairs[0], pairs[1]), mixed(pairs[2], pairs[3])];
    let near = mixed_ones(as_words(l0[0]), as_words(l1[0]));
    let far = mixed_ones(as_words(l0[1]), as_words(l1[1]));
    let [low, high] = [mixed_twos(near[0], far[0]), mixed_twos(near[1], far[1])];
    let p = [
        wide(as_bytes(low[0])),
        wide_high(as_bytes(low[0])),
        wide(as_bytes(low[1])),
        wide_high(as_bytes(low[1])),
        wide(as_bytes(high[0])),
        wide_high(as_bytes(high[0])),
        wide(as_bytes(high[1])),
        wide_high(as_bytes(high[1])),
    ];
    let d = change(p, pq, segments);
    if !any(d) {
        return;
    }
    let both = held(minus(p[3], d), plus(p[4], d));
    let changed = bytes16(halves_mixed(both));
    for (&line, &two) in lines.iter().zip(changed.as_chunks::<2>().0) {
        rows.put(line, x + 3, two);
    }
}
