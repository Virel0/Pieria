//! Motion compensated prediction (clauses 8.3.2 and 8.3.6.5): a block of the reference
//! picture at a quarter-sample position, its out-of-bounds samples replicated from the edge,
//! interpolated with the bicubic or the bilinear filter.

use crate::frame::{Frame, Lines};

/// A reference picture's plane as a prediction reads it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reference<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) stride: usize,
    /// The picture's width in samples: columns past it repeat the last.
    pub(crate) width: usize,
    /// The frame's height in lines: lines past it repeat (clause 8.3.2).
    pub(crate) height: usize,
    /// Which frame lines the view covers.
    pub(crate) lines: Lines,
    /// Whether the frame was coded interlaced (as a frame or as fields): lines above and
    /// below it then repeat its first or last line of the same field, not its first or last.
    pub(crate) by_field: bool,
}

impl<'a> Reference<'a> {
    /// Plane `plane` of `frame`, whose pictures are `width` by `height` luma samples, seen
    /// through `lines`; `by_field` says whether the frame was coded interlaced.
    pub(crate) fn new(
        frame: &'a Frame,
        plane: usize,
        (width, height): (usize, usize),
        lines: Lines,
        by_field: bool,
    ) -> Self {
        let (data, stride) = frame.plane(plane);
        let shift = usize::from(plane != 0);
        Self {
            data,
            stride,
            width: (width + shift) >> shift,
            height: (height + shift) >> shift,
            lines,
            by_field,
        }
    }

    /// Where the view's line `y` starts in the plane, lines outside the frame replaced.
    #[inline(always)]
    fn line(&self, y: i32) -> usize {
        let line = self.lines.first as i32 + y * self.lines.step as i32;
        let last = self.height as i32 - 1;
        let line = if line < 0 {
            if self.by_field { line & 1 } else { 0 }
        } else if line > last {
            if self.by_field {
                last - ((last - line) & 1)
            } else {
                last
            }
        } else {
            line
        };
        line.max(0) as usize * self.stride
    }

    /// Copies the `w` by `h` samples at (`x`, `y`) into `out`, `pitch` apart.
    #[inline]
    fn fetch(&self, x: i32, y: i32, w: usize, h: usize, out: &mut [u8], pitch: usize) {
        let inside = x >= 0 && x as usize + w <= self.width;
        let last = self.width as i32 - 1;
        for (j, row) in out.chunks_mut(pitch).take(h).enumerate() {
            let start = self.line(y + j as i32);
            if inside
                && let (Some(src), Some(dst)) = (
                    self.data.get(start + x as usize..start + x as usize + w),
                    row.get_mut(..w),
                )
            {
                dst.copy_from_slice(src);
                continue;
            }
            for (i, o) in row.iter_mut().take(w).enumerate() {
                let sx = (x + i as i32).clamp(0, last.max(0)) as usize;
                *o = self.data.get(start + sx).copied().unwrap_or(0);
            }
        }
    }
}

/// The widest and highest block predicted at once.
pub(crate) const MAX: usize = 16;

/// A fetched patch: the block with one sample before and two after each way.
const PATCH: usize = MAX + 3;

/// The bicubic filters by quarter-sample shift, and each one's shift (clause 8.3.6.5.2).
const TAPS: [([i32; 4], u32); 4] = [
    ([0, 1, 0, 0], 0),
    ([-4, 53, 18, -3], 6),
    ([-1, 9, 9, -1], 4),
    ([-3, 18, 53, -4], 6),
];

#[inline(always)]
fn tap(f: &[i32; 4], s: [i32; 4]) -> i32 {
    f[0] * s[0] + f[1] * s[1] + f[2] * s[2] + f[3] * s[3]
}

/// Predicts the `w` by `h` luma block at quarter-sample position (`x`, `y`) of `r` into
/// `out`, [`MAX`] samples a row. `rnd` is the rounding control value.
pub(crate) fn luma(
    r: &Reference<'_>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    bicubic: bool,
    rnd: i32,
    out: &mut [u8; MAX * MAX],
) {
    let (fx, fy) = ((x & 3) as usize, (y & 3) as usize);
    let (ix, iy) = (x >> 2, y >> 2);
    if fx == 0 && fy == 0 {
        r.fetch(ix, iy, w, h, out, MAX);
        return;
    }
    if !bicubic {
        bilinear(r, (x, y), (w, h), rnd, out);
        return;
    }
    let mut patch = [0u8; PATCH * PATCH];
    r.fetch(ix - 1, iy - 1, w + 3, h + 3, &mut patch, PATCH);
    let (hf, hs) = TAPS.get(fx).copied().unwrap_or(TAPS[0]);
    let (vf, vs) = TAPS.get(fy).copied().unwrap_or(TAPS[0]);
    let lines = patch.as_chunks::<PATCH>().0;
    let rows = out.as_chunks_mut::<MAX>().0.iter_mut().take(h);
    if fy == 0 {
        let round = (1 << (hs - 1)) - rnd;
        for (row, line) in rows.zip(lines.iter().skip(1)) {
            for (o, s) in row.iter_mut().take(w).zip(line.windows(4)) {
                let s = [s[0], s[1], s[2], s[3]].map(i32::from);
                *o = ((tap(&hf, s) + round) >> hs).clamp(0, 255) as u8;
            }
        }
    } else if fx == 0 {
        let round = (1 << (vs - 1)) - (1 - rnd);
        for (row, four) in rows.zip(lines.windows(4)) {
            let [a, b, c, d] = [&four[0], &four[1], &four[2], &four[3]];
            let columns = a.iter().zip(b).zip(c.iter().zip(d)).skip(1);
            for (o, ((&a, &b), (&c, &d))) in row.iter_mut().take(w).zip(columns) {
                let s = [a, b, c, d].map(i32::from);
                *o = ((tap(&vf, s) + round) >> vs).clamp(0, 255) as u8;
            }
        }
    } else {
        // Vertically first, kept unclipped, then horizontally.
        let shift = hs + vs - 7;
        let round = (1 << (shift - 1)) - 1 + rnd;
        for (row, four) in rows.zip(lines.windows(4)) {
            let [a, b, c, d] = [&four[0], &four[1], &four[2], &four[3]];
            let mut mid = [0i32; PATCH];
            let columns = a.iter().zip(b).zip(c.iter().zip(d));
            for (m, ((&a, &b), (&c, &d))) in mid.iter_mut().zip(columns) {
                *m = (tap(&vf, [a, b, c, d].map(i32::from)) + round) >> shift;
            }
            for (o, s) in row.iter_mut().take(w).zip(mid.windows(4)) {
                let s = [s[0], s[1], s[2], s[3]];
                *o = ((tap(&hf, s) + 64 - rnd) >> 7).clamp(0, 255) as u8;
            }
        }
    }
}

/// Predicts the `w` by `h` block at quarter-sample position (`x`, `y`) of `r` with the
/// bilinear filter (clause 8.3.6.5.1), as every colour difference block is.
pub(crate) fn bilinear(
    r: &Reference<'_>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    rnd: i32,
    out: &mut [u8; MAX * MAX],
) {
    let (fx, fy) = (x & 3, y & 3);
    let (ix, iy) = (x >> 2, y >> 2);
    if fx == 0 && fy == 0 {
        r.fetch(ix, iy, w, h, out, MAX);
        return;
    }
    let mut patch = [0u8; PATCH * PATCH];
    r.fetch(ix, iy, w + 1, h + 1, &mut patch, PATCH);
    let weights = [(4 - fx) * (4 - fy), fx * (4 - fy), (4 - fx) * fy, fx * fy];
    let lines = patch.as_chunks::<PATCH>().0;
    let rows = out.as_chunks_mut::<MAX>().0.iter_mut().take(h);
    for (row, two) in rows.zip(lines.windows(2)) {
        let pairs = two[0].windows(2).zip(two[1].windows(2));
        for (o, (top, bottom)) in row.iter_mut().take(w).zip(pairs) {
            let sum = weights[0] * i32::from(top[0])
                + weights[1] * i32::from(top[1])
                + weights[2] * i32::from(bottom[0])
                + weights[3] * i32::from(bottom[1]);
            *o = ((sum + 8 - rnd) >> 4) as u8;
        }
    }
}

/// Replaces each sample of `a` with its average with `b`'s, rounded up (clause 8.4.5.3).
pub(crate) fn average(a: &mut [u8; MAX * MAX], b: &[u8; MAX * MAX]) {
    for (a, &b) in a.iter_mut().zip(b) {
        *a = ((u16::from(*a) + u16::from(b) + 1) >> 1) as u8;
    }
}

/// Writes the `w` by `h` prediction `pred` at `start` of `plane`, lines `pitch` apart.
#[inline]
pub(crate) fn put(
    plane: &mut [u8],
    start: usize,
    pitch: usize,
    pred: &[u8; MAX * MAX],
    (w, h): (usize, usize),
) {
    for (j, row) in pred.chunks(MAX).take(h).enumerate() {
        if let (Some(dst), Some(src)) = (
            plane.get_mut(start + j * pitch..start + j * pitch + w),
            row.get(..w),
        ) {
            dst.copy_from_slice(src);
        }
    }
}

#[cfg(test)]
mod tests;
