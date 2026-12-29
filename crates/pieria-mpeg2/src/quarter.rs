//! MPEG-4 Part 2's predictions at quarter samples: the half samples between samples by a filter of
//! eight taps, which sees nothing past the block but one sample and mirrors the rest at the
//! block's ends, and the quarter samples as means of those and the samples beside them
//! (`docs/observations/mpeg4-part2.md`). First across, then down.

use crate::predict::{Target, View};

/// Where a block goes from a whole sample, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quarter {
    /// How many quarters of a sample to the right, 0 to 3.
    pub right: u8,
    /// How many quarters of a line down.
    pub down: u8,
    /// Whether halves round down rather than up.
    pub floor: bool,
    /// Whether to average with what the target holds, halves rounded up.
    pub average: bool,
}

/// The sample `f` quarters after sample `i` of a line of `n + 1`.
fn moved(line: impl Fn(usize) -> u8, i: usize, n: usize, f: u8, floor: bool) -> u8 {
    let near = line(i + usize::from(f == 3));
    if f == 0 {
        return near;
    }
    // Tap `k` lies 3 before `i` for the first and 4 after for the last; past the ends, the line is
    // mirrored between samples.
    let tap = |k: usize| {
        let at = (i + k) as i32 - 3;
        let last = n as i32;
        let at = if at < 0 {
            -1 - at
        } else {
            at.min(2 * last + 1 - at)
        };
        i32::from(line(at.max(0) as usize))
    };
    let sum =
        20 * (tap(3) + tap(4)) - 6 * (tap(2) + tap(5)) + 3 * (tap(1) + tap(6)) - (tap(0) + tap(7));
    let half = ((sum + 16 - i32::from(floor)) >> 5).clamp(0, 255);
    if f == 2 {
        half as u8
    } else {
        ((half + i32::from(near) + i32::from(!floor)) >> 1) as u8
    }
}

/// Predicts a block `W` samples wide, 8 or 16, and 8 or 16 lines high from `src` at (x, y), moved by
/// `by`. Lines that aren't in the planes are left.
pub(crate) fn predict<const W: usize>(
    src: &View<'_>,
    (x, y): (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) {
    let n = t.height.min(16);
    let mut rows = [[0; W]; 17];
    let first = src.start + y * src.stride + x;
    for (j, row) in rows.iter_mut().enumerate().take(n + 1) {
        let line = src.data.get(first + j * src.stride..).unwrap_or_default();
        for (i, o) in row.iter_mut().enumerate() {
            let sample = |i: usize| line.get(i).copied().unwrap_or(0);
            *o = moved(sample, i, W, by.right, by.floor);
        }
    }
    for j in 0..n {
        let at = t.offset + j * t.stride;
        for (i, o) in (t.data.iter_mut().skip(at).take(W)).enumerate() {
            let sample = |j: usize| rows.get(j).and_then(|r| r.get(i)).copied().unwrap_or(0);
            let v = moved(sample, j, n, by.down, by.floor);
            *o = if by.average {
                ((u16::from(*o) + u16::from(v) + 1) >> 1) as u8
            } else {
                v
            };
        }
    }
}
