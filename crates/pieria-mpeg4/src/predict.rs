//! Forming predictions from a reference frame: at whole and half samples as H.263 does, rounding up
//! or down as the picture says, and at quarter samples with an 8-tap filter that sees nothing past
//! the block but one sample, the others mirrored at its edges
//! (`docs/observations/mpeg4-part2.md`).

use pieria_mpeg2::parts::{self, Quarter, predict, predict_pair, predict_quarter};

/// A plane of a reference frame, or one of its fields.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) start: usize,
    pub(crate) stride: usize,
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// How many of the frame's lines apart its own are, and which of the frame's is its first.
    pub(crate) step: i32,
    pub(crate) first: i32,
}

impl<'a> View<'a> {
    /// One field: the top or the `bottom` one.
    pub(crate) fn field(self, bottom: bool) -> Self {
        Self {
            start: self.start + if bottom { self.stride } else { 0 },
            stride: self.stride * 2,
            height: self.height / 2,
            step: 2,
            first: i32::from(bottom),
            ..self
        }
    }

    /// It as MPEG-2's predictions take it.
    #[inline(always)]
    fn part(&self) -> parts::View<'a> {
        parts::View {
            data: self.data,
            start: self.start,
            stride: self.stride,
            width: self.width,
            height: self.height,
        }
    }

    /// The plane's samples from (x, y) on, if it holds `w` by `h` of them there.
    #[inline(always)]
    fn within(&self, (x, y): (i32, i32), (w, h): (usize, usize)) -> Option<&'a [u8]> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        let fits = x + w <= self.width && y + h <= self.height;
        let at = self.start + y * self.stride + x;
        self.data.get(at..).filter(|_| fits)
    }

    /// Copies the `w` by `h` samples from (x, y) with the plane's edge going on past it: above and
    /// below a field, the frame's edge line, whichever field that is.
    #[cold]
    fn copy(&self, (x, y): (i32, i32), (w, h): (usize, usize)) -> [u8; COPY * COPY] {
        let mut copy = [0; COPY * COPY];
        let last = self.width.saturating_sub(1) as i32;
        let across: [usize; COPY] = std::array::from_fn(|i| (x + i as i32).clamp(0, last) as usize);
        let inside = usize::try_from(x).ok().filter(|x| x + COPY <= self.width);
        for (line, j) in copy.as_chunks_mut::<COPY>().0.iter_mut().take(h).zip(0..) {
            let line_of_frame = (y + j) * self.step + self.first;
            let y = line_of_frame.clamp(0, self.height as i32 * self.step - 1) as usize;
            let from = y * (self.stride / self.step.max(1) as usize);
            let src = self.data.get(from..from + self.width).unwrap_or_default();
            if let Some(whole) = inside.and_then(|x| src.get(x..)?.first_chunk()) {
                *line = *whole;
                continue;
            }
            for (o, &x) in line.iter_mut().zip(&across).take(w) {
                *o = src.get(x).copied().unwrap_or(128);
            }
        }
        copy
    }
}

/// The most samples a prediction reads across or down: a macroblock's and one more.
pub(crate) const COPY: usize = 17;

/// Where a prediction goes: lines of `data` from `offset`, `stride` apart, `lines` of them.
#[derive(Debug)]
pub(crate) struct Target<'a> {
    pub(crate) data: &'a mut [u8],
    pub(crate) offset: usize,
    pub(crate) stride: usize,
    pub(crate) lines: usize,
}

/// How predictions are put together.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Style {
    /// Whether means round down.
    pub(crate) down: bool,
    /// Whether to average with what the target holds, for the second of two directions.
    pub(crate) average: bool,
}

impl Target<'_> {
    /// Its first `width` samples across, as MPEG-2's predictions take them.
    #[inline(always)]
    fn part(&mut self, width: usize) -> parts::Target<'_> {
        parts::Target {
            data: self.data,
            offset: self.offset,
            stride: self.stride,
            width,
            height: self.lines,
        }
    }

    /// Its lines, `W` samples of each.
    #[inline(always)]
    fn rows<const W: usize>(&mut self) -> impl Iterator<Item = &mut [u8; W]> {
        let rows = self.data.get_mut(self.offset..).unwrap_or_default();
        rows.chunks_mut(self.stride.max(1))
            .take(self.lines)
            .filter_map(<[u8]>::first_chunk_mut)
    }

    /// Puts `lines`, `W` samples each, in the target, or averages them with what it holds.
    pub(crate) fn put<const W: usize>(&mut self, lines: &[[u8; W]], average: bool) {
        for (out, line) in self.rows().zip(lines) {
            if average {
                put::<W, true>(out, line);
            } else {
                put::<W, false>(out, line);
            }
        }
    }
}

/// Puts `line` in `out`, or its mean with what `out` holds where it is the second of two (`TWO`).
#[inline(always)]
fn put<const W: usize, const TWO: bool>(out: &mut [u8; W], line: &[u8; W]) {
    if TWO {
        for (o, &l) in out.iter_mut().zip(line) {
            *o = ((u16::from(*o) + u16::from(l) + 1) >> 1) as u8;
        }
    } else {
        *out = *line;
    }
}

/// Predicts a block `W` samples wide, 8 or 16, at (x, y) moved by `vector`, in half samples.
pub(crate) fn half<const W: usize>(
    src: &View<'_>,
    (x, y): (i32, i32),
    vector: [i32; 2],
    style: Style,
    t: &mut Target<'_>,
) {
    let (hx, hy) = (vector[0] & 1 == 1, vector[1] & 1 == 1);
    let at = (x + (vector[0] >> 1), y + (vector[1] >> 1));
    let size = (W + usize::from(hx), t.lines + usize::from(hy));
    let flags = (hx, hy, style.average);
    let mut t = t.part(W);
    if src.within(at, size).is_some() {
        let at = (at.0 as usize, at.1 as usize);
        means::<W>(&src.part(), at, flags, style.down, &mut t);
    } else {
        let copy = src.copy(at, size);
        means::<W>(&copied(&copy, size), (0, 0), flags, style.down, &mut t);
    }
}

/// [`half`] for both chroma planes, 8 samples wide.
pub(crate) fn half_pair(
    [cb, cr]: [&View<'_>; 2],
    (x, y): (i32, i32),
    vector: [i32; 2],
    style: Style,
    [t_cb, t_cr]: [&mut Target<'_>; 2],
) {
    let (hx, hy) = (vector[0] & 1 == 1, vector[1] & 1 == 1);
    let at = (x + (vector[0] >> 1), y + (vector[1] >> 1));
    let size = (8 + usize::from(hx), t_cb.lines + usize::from(hy));
    if cb.within(at, size).is_some() && cr.within(at, size).is_some() {
        let at = (at.0 as usize, at.1 as usize);
        let flags = (hx, hy, style.average);
        let src = [&cb.part(), &cr.part()];
        let t = [&mut t_cb.part(8), &mut t_cr.part(8)];
        if style.down {
            predict_pair::<true>(src, at, flags, t);
        } else {
            predict_pair::<false>(src, at, flags, t);
        }
    } else {
        half::<8>(cb, (x, y), vector, style, t_cb);
        half::<8>(cr, (x, y), vector, style, t_cr);
    }
}

/// What [`View::copy`] gave, as a plane.
fn copied(copy: &[u8], (width, height): (usize, usize)) -> parts::View<'_> {
    parts::View {
        data: copy,
        start: 0,
        stride: COPY,
        width,
        height,
    }
}

fn means<const W: usize>(
    src: &parts::View<'_>,
    at: (usize, usize),
    flags: (bool, bool, bool),
    down: bool,
    t: &mut parts::Target<'_>,
) {
    if down {
        predict::<W, true>(src, at, flags, t);
    } else {
        predict::<W, false>(src, at, flags, t);
    }
}

/// Predicts a block `W` samples wide, 8 or 16, at (x, y) moved by `vector`, in quarter samples.
pub(crate) fn quarter<const W: usize>(
    src: &View<'_>,
    (x, y): (i32, i32),
    vector: [i32; 2],
    style: Style,
    t: &mut Target<'_>,
) {
    let (fx, fy) = (vector[0] & 3, vector[1] & 3);
    if fx | fy == 0 {
        return half::<W>(src, (x, y), [vector[0] >> 1, vector[1] >> 1], style, t);
    }
    let at = (x + (vector[0] >> 2), y + (vector[1] >> 2));
    let size = (W + 1, t.lines + 1);
    let by = Quarter {
        right: fx as u8,
        down: fy as u8,
        floor: style.down,
        average: style.average,
    };
    let mut t = t.part(W);
    if src.within(at, size).is_some() {
        predict_quarter::<W>(&src.part(), (at.0 as usize, at.1 as usize), by, &mut t);
    } else {
        let copy = src.copy(at, size);
        predict_quarter::<W>(&copied(&copy, size), (0, 0), by, &mut t);
    }
}
