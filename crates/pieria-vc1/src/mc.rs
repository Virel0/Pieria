//! Motion compensated prediction (clauses 8.3.2 and 8.3.6.5): a block of the reference
//! picture at a quarter-sample position, its out-of-bounds samples replicated from the edge,
//! interpolated with the bicubic or the bilinear filter.

use crate::frame::{Frame, Lines};
use crate::simd::{self, Part, Place, Source};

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

    /// Where the block of `w` by `h` samples at (`x`, `y`) lies in the plane, if it and the
    /// samples its filter needs around it, `before` and `after` it each way, all lie in the
    /// picture.
    #[inline(always)]
    fn inside(
        &self,
        (x, y): (i32, i32),
        (w, h): (usize, usize),
        before: (usize, usize),
        after: (usize, usize),
    ) -> Option<Source<'a>> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        let last = self.lines.first + (y + h + after.1 - 1) * self.lines.step;
        let fits =
            x >= before.0 && y >= before.1 && x + w + after.0 <= self.width && last < self.height;
        fits.then_some(Source {
            data: self.data,
            at: self.lines.at(y, self.stride) + x,
            stride: self.stride * self.lines.step,
        })
    }

    /// The `size` samples at `at`, some of them outside the picture, copied into `patch`.
    fn patch<'p>(
        &self,
        at: (i32, i32),
        size: (usize, usize),
        patch: &'p mut [u8; PATCH * PATCH],
    ) -> Source<'p> {
        self.fetch(at.0, at.1, size.0, size.1, patch, PATCH);
        Source {
            data: patch,
            at: 0,
            stride: PATCH,
        }
    }

    /// Copies the `w` by `h` samples at (`x`, `y`) into `out`, `pitch` apart.
    #[inline]
    fn fetch(&self, x: i32, y: i32, w: usize, h: usize, out: &mut [u8], pitch: usize) {
        // How many samples of a row lie left of the picture, and how many then in it.
        let left = x.unsigned_abs() as usize * usize::from(x < 0);
        let left = left.min(w);
        let from = (x.max(0) as usize).min(self.width.saturating_sub(1));
        let inside = (w - left).min(self.width - from);
        for (j, row) in out.chunks_mut(pitch).take(h).enumerate() {
            let start = self.line(y + j as i32);
            let line = self.data.get(start..start + self.width).unwrap_or_default();
            let (Some(source), Some(row)) = (line.get(from..from + inside), row.get_mut(..w))
            else {
                continue;
            };
            let (before, rest) = row.split_at_mut(left);
            let (middle, after) = rest.split_at_mut(inside);
            before.fill(line.first().copied().unwrap_or(0));
            middle.copy_from_slice(source);
            after.fill(line.last().copied().unwrap_or(0));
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
/// `out`; `w` is 16 or 8. `rnd` is the rounding control value.
pub(crate) fn luma<'o>(
    r: &Reference<'_>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    bicubic: bool,
    rnd: i32,
    out: impl Into<Place<'o>>,
) {
    let out = out.into();
    let (fx, fy) = ((x & 3) as usize, (y & 3) as usize);
    if !bicubic || (fx, fy) == (0, 0) {
        bilinear(r, (x, y), (w, h), rnd, out);
        return;
    }
    let part = Part {
        fx,
        fy,
        size: (w, h),
        rnd: rnd as i16,
    };
    let (across, down) = (usize::from(fx != 0), usize::from(fy != 0));
    let (before, after) = ((across, down), (2 * across, 2 * down));
    if let Some(src) = r.inside((x >> 2, y >> 2), (w, h), before, after) {
        simd::bicubic(src, part, out);
        return;
    }
    let mut patch = [0u8; PATCH * PATCH];
    let first = ((x >> 2) - 1, (y >> 2) - 1);
    r.fetch(first.0, first.1, w + 3, h + 3, &mut patch, PATCH);
    let src = Source {
        data: &patch,
        at: PATCH + 1,
        stride: PATCH,
    };
    simd::bicubic(src, part, out);
}

/// The lines from `place` on.
fn rows(place: Place<'_>) -> impl Iterator<Item = &mut [u8]> {
    let from = place.data.get_mut(place.at..).unwrap_or_default();
    from.chunks_mut(place.pitch.max(1))
}

/// [`simd::bicubic`] as the standard words it.
pub(crate) fn bicubic_twin(src: Source<'_>, part: Part, out: Place<'_>) {
    let (w, h) = part.size;
    let rnd = i32::from(part.rnd);
    let (hf, hs) = TAPS.get(part.fx).copied().unwrap_or(TAPS[0]);
    let (vf, vs) = TAPS.get(part.fy).copied().unwrap_or(TAPS[0]);
    let get = |x: usize, y: usize| {
        // Counted from a sample before the block and a line above it.
        let at = (src.at + x + y * src.stride).wrapping_sub(src.stride + 1);
        src.data.get(at).copied().map_or(0, i32::from)
    };
    for (y, row) in rows(out).enumerate().take(h) {
        for (x, o) in row.iter_mut().enumerate().take(w) {
            let down = |x: usize| tap(&vf, [0, 1, 2, 3].map(|k| get(x, y + k)));
            let v = if part.fy == 0 {
                let round = (1 << (hs - 1)) - rnd;
                (tap(&hf, [0, 1, 2, 3].map(|k| get(x + k, y + 1))) + round) >> hs
            } else if part.fx == 0 {
                (down(x + 1) + (1 << (vs - 1)) - (1 - rnd)) >> vs
            } else {
                // Vertically first, kept unclipped, then horizontally.
                let shift = hs + vs - 7;
                let round = (1 << (shift - 1)) - 1 + rnd;
                let mid = [0, 1, 2, 3].map(|k| (down(x + k) + round) >> shift);
                (tap(&hf, mid) + 64 - rnd) >> 7
            };
            *o = v.clamp(0, 255) as u8;
        }
    }
}

/// Predicts the `w` by `h` block at quarter-sample position (`x`, `y`) of `r` with the
/// bilinear filter (clause 8.3.6.5.1) into `out`; `w` is 16 or 8.
pub(crate) fn bilinear<'o>(
    r: &Reference<'_>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    rnd: i32,
    out: impl Into<Place<'o>>,
) {
    let out = out.into();
    let (fx, fy) = ((x & 3) as usize, (y & 3) as usize);
    let part = Part {
        fx,
        fy,
        size: (w, h),
        rnd: rnd as i16,
    };
    let after = (usize::from(fx != 0), usize::from(fy != 0));
    let mut patch;
    let src = match r.inside((x >> 2, y >> 2), (w, h), (0, 0), after) {
        Some(src) => src,
        None => {
            patch = [0u8; PATCH * PATCH];
            r.patch((x >> 2, y >> 2), (w + 1, h + 1), &mut patch)
        }
    };
    match (fx, fy) {
        (0, 0) => copy(src, (w, h), out),
        _ => simd::bilinear(src, part, out),
    }
}

/// Copies a block of `w` by `h` samples, `w` being 16, 8 or 4.
#[inline]
fn copy(src: Source<'_>, (w, h): (usize, usize), out: Place<'_>) {
    match w {
        16 => simd::copy::<16>(src, h, out),
        8 => simd::copy::<8>(src, h, out),
        _ => simd::copy::<4>(src, h, out),
    }
}

/// Predicts the `w` by `h` blocks at quarter-sample position (`x`, `y`) of both colour
/// difference planes `r` as [`bilinear`] does; `w` is 8 or 4.
pub(crate) fn chroma(
    [cb, cr]: [Reference<'_>; 2],
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    rnd: i32,
    outs: [Place<'_>; 2],
) {
    let (fx, fy) = ((x & 3) as usize, (y & 3) as usize);
    let whole = (fx, fy) == (0, 0);
    let after = usize::from(!whole);
    let mut patches;
    let at = (x >> 2, y >> 2);
    let srcs = match cb.inside(at, (w, h), (0, 0), (after, after)) {
        Some(src) => {
            let other = Source {
                data: cr.data,
                ..src
            };
            [src, other]
        }
        None => {
            patches = [[0u8; PATCH * PATCH]; 2];
            let [one, two] = &mut patches;
            let size = (w + 1, h + 1);
            [cb.patch(at, size, one), cr.patch(at, size, two)]
        }
    };
    if whole {
        for (src, out) in srcs.into_iter().zip(outs) {
            copy(src, (w, h), out);
        }
        return;
    }
    let part = Part {
        fx,
        fy,
        size: (w, h),
        rnd: rnd as i16,
    };
    simd::bilinear_pair(srcs, part, outs);
}

/// [`simd::bilinear`] as the standard words it.
pub(crate) fn bilinear_twin(src: Source<'_>, part: Part, out: Place<'_>) {
    let (w, h) = part.size;
    let (fx, fy) = (part.fx as i32, part.fy as i32);
    let get = |x: usize, y: usize| {
        let at = src.at + x + y * src.stride;
        src.data.get(at).copied().map_or(0, i32::from)
    };
    for (y, row) in rows(out).enumerate().take(h) {
        for (x, o) in row.iter_mut().enumerate().take(w) {
            let sum = (4 - fx) * (4 - fy) * get(x, y)
                + fx * (4 - fy) * get(x + 1, y)
                + (4 - fx) * fy * get(x, y + 1)
                + fx * fy * get(x + 1, y + 1);
            *o = ((sum + 8 - i32::from(part.rnd)) >> 4) as u8;
        }
    }
}

/// Replaces each sample of the 16 × 16 at `a` with its average with `b`'s, rounded up (clause
/// 8.4.5.3).
#[cfg(test)]
pub(crate) fn average<'o>(a: impl Into<Place<'o>>, b: &[u8; MAX * MAX]) {
    let from = Source {
        data: b,
        at: 0,
        stride: MAX,
    };
    simd::average(a.into(), from, (MAX, MAX));
}

/// [`simd::average`] a sample at a time.
pub(crate) fn average_twin(to: Place<'_>, from: Source<'_>, (w, h): (usize, usize)) {
    let from = from
        .data
        .get(from.at..)
        .unwrap_or_default()
        .chunks(from.stride);
    for (to, from) in rows(to).zip(from).take(h) {
        for (a, &b) in to.iter_mut().zip(from).take(w) {
            *a = ((u16::from(*a) + u16::from(b) + 1) >> 1) as u8;
        }
    }
}

#[cfg(test)]
mod tests;
