//! Forming predictions (H.262 7.6.4): a block of samples read from a reference field or frame
//! at a motion vector's offset, with half-sample positions interpolated, put into the picture
//! or averaged with the prediction already there (7.6.7).

/// A plane of a reference frame, or one of its fields: its samples, where its first line
/// starts, the distance between its lines, and its size.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    /// The samples.
    pub data: &'a [u8],
    /// Where the first line starts.
    pub start: usize,
    /// From one line's start to the next's.
    pub stride: usize,
    /// Samples in a line.
    pub width: usize,
    /// How many lines.
    pub height: usize,
}

impl<'a> View<'a> {
    /// The whole plane `data`, `width` by `height`.
    pub(crate) fn frame(data: &'a [u8], width: usize, height: usize) -> Self {
        Self {
            data,
            start: 0,
            stride: width,
            width,
            height,
        }
    }

    /// One field of `frame`: parity 0 the top field, 1 the bottom.
    pub(crate) fn field(frame: Self, parity: usize) -> Self {
        Self {
            data: frame.data,
            start: frame.start + parity * frame.stride,
            stride: frame.stride * 2,
            width: frame.width,
            height: frame.height / 2,
        }
    }

    /// The sample at (x, y), the nearest one inside the plane for a place outside it: a
    /// conforming stream never points outside (7.6.3.8), and a damaged one reads the edge.
    #[inline]
    fn at(&self, x: isize, y: isize) -> u16 {
        let x = x.clamp(0, self.width as isize - 1) as usize;
        let y = y.clamp(0, self.height as isize - 1) as usize;
        let i = self.start + y * self.stride + x;
        u16::from(self.data.get(i).copied().unwrap_or(128))
    }
}

/// Where a prediction goes: a `width` by `height` block of `data` starting at `offset`, lines
/// `stride` apart.
#[derive(Debug)]
pub struct Target<'a> {
    /// The samples it is in.
    pub data: &'a mut [u8],
    /// Where its first line starts.
    pub offset: usize,
    /// From one line's start to the next's.
    pub stride: usize,
    /// Samples in a line.
    pub width: usize,
    /// How many lines.
    pub height: usize,
}

/// A picture's three planes and a place in them: luma's, and the one both chroma planes share.
#[derive(Debug, Clone, Copy)]
pub struct Planes<'a> {
    /// The samples: luma, Cb, Cr.
    pub planes: [&'a [u8]; 3],
    /// Where the place is in luma, and in each chroma plane.
    pub at: [usize; 2],
    /// From one line's start to the next's in each.
    pub stride: [usize; 2],
}

/// [`Planes`] to write to.
#[derive(Debug)]
pub struct PlanesMut<'a> {
    /// The samples: luma, Cb, Cr.
    pub planes: [&'a mut [u8]; 3],
    /// Where the place is in luma, and in each chroma plane.
    pub at: [usize; 2],
    /// From one line's start to the next's in each.
    pub stride: [usize; 2],
}

/// How a macroblock's prediction is formed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Halves {
    /// Whether luma's is half a sample to the right, and half a line down; none where luma is left
    /// alone.
    pub luma: Option<(bool, bool)>,
    /// Whether chroma's is.
    pub chroma: (bool, bool),
    /// Whether means of samples round down.
    pub down: bool,
    /// Whether to average with what the target holds.
    pub average: bool,
}

/// Predicts the 16 by 16 luma samples and 8 by 8 of each chroma plane at `to` from those at `src`,
/// and says whether it did: nothing is written unless the planes hold 17 lines of 17 luma samples
/// and 9 of 9 chroma samples from there on, more than some predictions read. Luma left alone is
/// not asked for. The twin of `crate::simd::macroblock`.
pub(crate) fn macroblock(src: &Planes<'_>, by: Halves, to: &mut PlanesMut<'_>) -> bool {
    let size = [16, 8, 8];
    let plane = |place: [usize; 2], i: usize| if i == 0 { place[0] } else { place[1] };
    let holds = |len: usize, at: usize, stride: usize, size: usize| {
        let last = at.saturating_add((size - 1).saturating_mul(stride));
        stride >= size && last.saturating_add(size) <= len
    };
    let skip = usize::from(by.luma.is_none());
    let read = src.planes.iter().zip(size).enumerate().skip(skip);
    let written = to.planes.iter().zip(size).enumerate().skip(skip);
    if !(read.map(|(i, (p, n))| holds(p.len(), plane(src.at, i), plane(src.stride, i), n + 1)))
        .chain(written.map(|(i, (p, n))| holds(p.len(), plane(to.at, i), plane(to.stride, i), n)))
        .all(|holds| holds)
    {
        return false;
    }
    for (i, (data, (from, size))) in (to.planes.iter_mut())
        .zip(src.planes.iter().zip(size))
        .enumerate()
        .skip(skip)
    {
        let view = View {
            data: from,
            start: plane(src.at, i),
            stride: plane(src.stride, i),
            width: size + 1,
            height: size + 1,
        };
        let mut t = Target {
            data,
            offset: plane(to.at, i),
            stride: plane(to.stride, i),
            width: size,
            height: size,
        };
        let (hx, hy) = by.luma.filter(|_| i == 0).unwrap_or(by.chroma);
        let flags = (hx, hy, by.average);
        match (size, by.down) {
            (16, false) => width::<16, false>(&view, 0, 0, flags, &mut t),
            (16, true) => width::<16, true>(&view, 0, 0, flags, &mut t),
            (_, false) => width::<8, false>(&view, 0, 0, flags, &mut t),
            (_, true) => width::<8, true>(&view, 0, 0, flags, &mut t),
        }
    }
    true
}

/// Predicts `target` from `src` at (x, y) moved by `vector` in half samples, putting the
/// prediction there or, with `average`, averaging it with what is there (`(a + b) // 2`).
pub(crate) fn predict(
    src: &View<'_>,
    x: isize,
    y: isize,
    vector: [i32; 2],
    t: &mut Target<'_>,
    average: bool,
) {
    // int_vec = vector DIV 2 (towards minus infinity), and the half-sample flags.
    let (hx, hy) = (vector[0] & 1 == 1, vector[1] & 1 == 1);
    let x = x + (vector[0] >> 1) as isize;
    let y = y + (vector[1] >> 1) as isize;
    let inside = x >= 0
        && y >= 0
        && (x as usize) + t.width + usize::from(hx) <= src.width
        && (y as usize) + t.height + usize::from(hy) <= src.height;
    if !inside {
        return edges(src, x, y, (hx, hy), t, average);
    }
    let (x, y) = (x as usize, y as usize);
    match t.width {
        16 => crate::simd::lines::<16, false>(src, x, y, (hx, hy, average), t),
        8 => crate::simd::lines::<8, false>(src, x, y, (hx, hy, average), t),
        _ => edges(src, x as isize, y as isize, (hx, hy), t, average),
    }
}

/// [`predict`] for two blocks 8 samples wide at the same place in two planes of the same
/// shape, both chroma planes, from `src` at (x, y) moved by `vector`: done together where every
/// sample they read is inside the planes.
pub(crate) fn predict_pair(
    src: [&View<'_>; 2],
    (x, y): (isize, isize),
    vector: [i32; 2],
    [cb, cr]: [&mut Target<'_>; 2],
    average: bool,
) {
    let [cb_src, cr_src] = src;
    let (hx, hy) = (vector[0] & 1 == 1, vector[1] & 1 == 1);
    let (vx, vy) = (x + (vector[0] >> 1) as isize, y + (vector[1] >> 1) as isize);
    let same = (cb_src.width, cb_src.height) == (cr_src.width, cr_src.height)
        && (cb.width, cb.height) == (cr.width, cr.height);
    let inside = vx >= 0
        && vy >= 0
        && (vx as usize) + cb.width + usize::from(hx) <= cb_src.width
        && (vy as usize) + cb.height + usize::from(hy) <= cb_src.height;
    if !(same && inside && cb.width == 8) {
        predict(cb_src, x, y, vector, cb, average);
        predict(cr_src, x, y, vector, cr, average);
        return;
    }
    let (vx, vy) = (vx as usize, vy as usize);
    crate::simd::lines_pair::<false>(src, vx, vy, (hx, hy, average), [cb, cr]);
}

/// The prediction of a block `W` samples wide where every sample it reads is inside the plane,
/// by [`lines`] for the half-sample flags and averaging, its half-sample means rounded up or, with
/// `DOWN`, down as only MPEG-4 Part 2 has them: the twin of `crate::simd::lines`.
#[inline]
pub(crate) fn width<const W: usize, const DOWN: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    match flags {
        (false, false, false) => lines::<W, DOWN, false, false, false>(src, x, y, t),
        (true, false, false) => lines::<W, DOWN, true, false, false>(src, x, y, t),
        (false, true, false) => lines::<W, DOWN, false, true, false>(src, x, y, t),
        (true, true, false) => lines::<W, DOWN, true, true, false>(src, x, y, t),
        (false, false, true) => lines::<W, DOWN, false, false, true>(src, x, y, t),
        (true, false, true) => lines::<W, DOWN, true, false, true>(src, x, y, t),
        (false, true, true) => lines::<W, DOWN, false, true, true>(src, x, y, t),
        (true, true, true) => lines::<W, DOWN, true, true, true>(src, x, y, t),
    }
}

/// The prediction where every sample it reads is inside the plane, a line at a time.
#[inline]
fn lines<const W: usize, const DOWN: bool, const HX: bool, const HY: bool, const AVG: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    t: &mut Target<'_>,
) {
    // Each line reads W samples, and the one after them for a half-sample position across.
    let next = usize::from(HX);
    let up = u16::from(!DOWN);
    let below = if HY { src.stride } else { 0 };
    for j in 0..t.height {
        let a = src.start + (y + j) * src.stride + x;
        let row = |at: usize, shift: usize| -> Option<&[u8; W]> {
            src.data
                .get(at + shift..at + shift + W)
                .and_then(|r| r.try_into().ok())
        };
        let (Some(p), Some(q), Some(r), Some(s)) = (
            row(a, 0),
            row(a, next),
            row(a + below, 0),
            row(a + below, next),
        ) else {
            return;
        };
        let mut line = [0u8; W];
        for (l, (((&a, &b), &c), &d)) in line.iter_mut().zip(p.iter().zip(q).zip(r).zip(s)) {
            let (a, b, c, d) = (u16::from(a), u16::from(b), u16::from(c), u16::from(d));
            *l = match (HX, HY) {
                (false, false) => a as u8,
                (true, false) => ((a + b + up) >> 1) as u8,
                (false, true) => ((a + c + up) >> 1) as u8,
                (true, true) => ((a + b + c + d + 1 + up) >> 2) as u8,
            };
        }
        let d = t.offset + j * t.stride;
        let Some(out) = t
            .data
            .get_mut(d..d + W)
            .and_then(|o| <&mut [u8; W]>::try_from(o).ok())
        else {
            return;
        };
        if AVG {
            for (o, &l) in out.iter_mut().zip(line.iter()) {
                *o = ((u16::from(*o) + u16::from(l) + 1) >> 1) as u8;
            }
        } else {
            *out = line;
        }
    }
}

/// The prediction a sample at a time, each read clamped to the plane.
fn edges(
    src: &View<'_>,
    x: isize,
    y: isize,
    (hx, hy): (bool, bool),
    t: &mut Target<'_>,
    average: bool,
) {
    for j in 0..t.height {
        for i in 0..t.width {
            let (sx, sy) = (x + i as isize, y + j as isize);
            let mut sum = src.at(sx, sy);
            let mut count = 1;
            if hx {
                sum += src.at(sx + 1, sy);
                count += 1;
            }
            if hy {
                sum += src.at(sx, sy + 1);
                count += 1;
            }
            if hx && hy {
                sum += src.at(sx + 1, sy + 1);
                count += 1;
            }
            let p = (sum + count / 2) / count;
            if let Some(o) = t.data.get_mut(t.offset + j * t.stride + i) {
                *o = if average {
                    ((u16::from(*o) + p + 1) >> 1) as u8
                } else {
                    p as u8
                };
            }
        }
    }
}

#[cfg(test)]
mod tests;
