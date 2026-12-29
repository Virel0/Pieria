//! Prediction from the samples around a block in its own frame (RFC 6386, 12), as they are before
//! the loop filter.

use crate::tables::{intra, sub};

/// The samples along two sides of a block of `N` by `N`: those `above` it, after the one at the
/// corner; and those to its `left`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Around<'a, const N: usize> {
    pub(crate) corner: u8,
    pub(crate) above: &'a [u8; N],
    pub(crate) left: &'a [u8; N],
    /// Whether the samples above, and to the left, are the frame's.
    pub(crate) inside: [bool; 2],
}

/// The lines of a block of `N` samples each, `stride` apart from `at` on in `plane`.
#[inline(always)]
fn lines<const N: usize>(
    plane: &mut [u8],
    at: usize,
    stride: usize,
) -> impl Iterator<Item = &mut [u8; N]> {
    let from = plane.get_mut(at..).unwrap_or_default();
    let lines = from.chunks_mut(stride.max(1)).take(N);
    lines.filter_map(|line| line.first_chunk_mut::<N>())
}

/// What is left of `a + b - corner` once held to a sample's range.
#[inline(always)]
fn gradient(a: u8, b: u8, corner: u8) -> u8 {
    (i16::from(a) + i16::from(b) - i16::from(corner)).clamp(0, 255) as u8
}

/// Predicts a block of the luma or the chroma whole, in `mode`.
pub(crate) fn whole<const N: usize>(
    mode: u8,
    around: &Around<'_, N>,
    plane: &mut [u8],
    at: usize,
    stride: usize,
) {
    let lines = lines::<N>(plane, at, stride);
    match mode {
        intra::V => lines.for_each(|line| *line = *around.above),
        intra::H => lines.zip(around.left).for_each(|(line, &l)| *line = [l; N]),
        intra::TM => {
            for (line, &l) in lines.zip(around.left) {
                for (sample, &a) in line.iter_mut().zip(around.above) {
                    *sample = gradient(l, a, around.corner);
                }
            }
        }
        _ => {
            let sum = |of: &[u8; N]| of.iter().map(|&v| u32::from(v)).sum::<u32>();
            let n = N as u32;
            let mean = match around.inside {
                [true, true] => (sum(around.above) + sum(around.left) + n) / (2 * n),
                [true, false] => (sum(around.above) + n / 2) / n,
                [false, true] => (sum(around.left) + n / 2) / n,
                [false, false] => 128,
            };
            lines.for_each(|line| *line = [mean as u8; N]);
        }
    }
}

/// The mean of two samples, rounded up.
#[inline(always)]
fn two(a: u8, b: u8) -> u8 {
    ((u16::from(a) + u16::from(b) + 1) >> 1) as u8
}

/// The mean of three, the middle one counted twice.
#[inline(always)]
fn three(a: u8, b: u8, c: u8) -> u8 {
    ((u16::from(a) + 2 * u16::from(b) + u16::from(c) + 2) >> 2) as u8
}

/// Predicts a subblock in `mode` from the eight samples `above` it and to the right of those, the
/// four to its `left` and the one at the `corner`.
pub(crate) fn subblock(
    mode: u8,
    (corner, above, left): (u8, &[u8; 8], &[u8; 4]),
    plane: &mut [u8],
    at: usize,
    stride: usize,
) {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = *above;
    let [l0, l1, l2, l3] = *left;
    let p = corner;
    let block = match mode {
        sub::TM => [l0, l1, l2, l3].map(|l| [a0, a1, a2, a3].map(|a| gradient(l, a, p))),
        sub::VE => {
            [[
                three(p, a0, a1),
                three(a0, a1, a2),
                three(a1, a2, a3),
                three(a2, a3, a4),
            ]; 4]
        }
        sub::HE => [
            [three(p, l0, l1); 4],
            [three(l0, l1, l2); 4],
            [three(l1, l2, l3); 4],
            [three(l2, l3, l3); 4],
        ],
        // The six others go along slanted lines: each names its lines' values in turn, and which
        // of them each sample is on.
        sub::LD => {
            let [b, c, d] = [three(a0, a1, a2), three(a1, a2, a3), three(a2, a3, a4)];
            let [e, f, g] = [three(a3, a4, a5), three(a4, a5, a6), three(a5, a6, a7)];
            let h = three(a6, a7, a7);
            [[b, c, d, e], [c, d, e, f], [d, e, f, g], [e, f, g, h]]
        }
        sub::RD => {
            let [b, c, d] = [three(l3, l2, l1), three(l2, l1, l0), three(l1, l0, p)];
            let [e, f, g] = [three(l0, p, a0), three(p, a0, a1), three(a0, a1, a2)];
            let h = three(a1, a2, a3);
            [[e, f, g, h], [d, e, f, g], [c, d, e, f], [b, c, d, e]]
        }
        sub::VR => {
            let [b, c, d] = [three(l2, l1, l0), three(l1, l0, p), three(l0, p, a0)];
            let [e, f, g] = [three(p, a0, a1), three(a0, a1, a2), three(a1, a2, a3)];
            let [i, j, k, l] = [two(p, a0), two(a0, a1), two(a1, a2), two(a2, a3)];
            [[i, j, k, l], [d, e, f, g], [c, i, j, k], [b, d, e, f]]
        }
        sub::VL => {
            let [b, c, d] = [three(a0, a1, a2), three(a1, a2, a3), three(a2, a3, a4)];
            let [e, f, g] = [three(a3, a4, a5), three(a4, a5, a6), three(a5, a6, a7)];
            let [i, j, k, l] = [two(a0, a1), two(a1, a2), two(a2, a3), two(a3, a4)];
            [[i, j, k, l], [b, c, d, e], [j, k, l, f], [c, d, e, g]]
        }
        sub::HD => {
            let [b, c, d] = [three(l3, l2, l1), three(l2, l1, l0), three(l1, l0, p)];
            let [e, f, g] = [three(l0, p, a0), three(p, a0, a1), three(a0, a1, a2)];
            let [i, j, k, l] = [two(l3, l2), two(l2, l1), two(l1, l0), two(l0, p)];
            [[l, e, f, g], [k, d, l, e], [j, c, k, d], [i, b, j, c]]
        }
        sub::HU => {
            let [b, c, d] = [three(l0, l1, l2), three(l1, l2, l3), three(l2, l3, l3)];
            let [i, j, k] = [two(l0, l1), two(l1, l2), two(l2, l3)];
            [[i, b, j, c], [j, c, k, d], [k, d, l3, l3], [l3; 4]]
        }
        _ => {
            let sum = |of: [u8; 4]| of.iter().map(|&v| u16::from(v)).sum::<u16>();
            [[((sum([a0, a1, a2, a3]) + sum(*left) + 4) >> 3) as u8; 4]; 4]
        }
    };
    lines::<4>(plane, at, stride)
        .zip(block)
        .for_each(|(line, row)| *line = row);
}

#[cfg(test)]
mod tests;
