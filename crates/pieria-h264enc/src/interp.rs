//! Inter prediction samples (ITU-T H.264, 8.4.2.2): luma at quarter samples, made from the
//! samples at whole and half places around a block, and chroma at eighth samples.

use std::cell::{Cell, RefCell};

use crate::mb::Vector;
use crate::pixels::mean_into;
use crate::plane::Window;
use crate::simd;

/// Lines and samples a [`Plane`] holds past a block of 16: one before it and one after.
const SIDE: usize = 18;

/// Samples a [`Plane`] takes of each line, for the filter's sake, and of those the ones from
/// its block's first on, whatever the block's width.
pub(crate) const TAKEN: usize = SIDE + 5;
pub(crate) const AFTER: usize = TAKEN - 3;

/// A line a plane is made from, two samples before the plane's first, with room past what it
/// takes for registers.
pub(crate) type Line<'a> = &'a [u8; 32];

/// Samples at one of the half places beside whole ones, those wanted from the first on.
pub(crate) type Plane = [[u8; SIDE]; SIDE];

/// The half places beside a whole sample G.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Half {
    /// b, half a sample right of it.
    Across,
    /// h, half a sample below it.
    Down,
    /// j, half a sample both ways.
    Centre,
}

/// The samples at half places around a block at a whole place, from one sample before it each way
/// to one after, each plane made when it is first asked for.
///
/// Every quarter sample is one of these, a whole one or the mean of two (table 8-12's formulas),
/// so every vector within three quarters of a sample of the block's is predicted from them.
pub(crate) struct Halves<'a> {
    window: &'a Window<'a>,
    /// The block's first sample in the picture, and its width and height, 8 or 16 each.
    start: (isize, isize),
    size: (usize, usize),
    /// By [`Half`].
    planes: [Lazy; 3],
}

/// A plane that is filled as it is asked for, in its place: nothing of it is moved.
#[derive(Default)]
struct Lazy {
    /// The columns made so far, from the first to one past the last; none to begin with.
    made: Cell<(usize, usize)>,
    plane: RefCell<Plane>,
}

/// The 6-tap filter's sum (8-241).
#[inline(always)]
fn taps(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32) -> i32 {
    a - 5 * b + 20 * c + 20 * d - 5 * e + f
}

/// Taps over each run of six lines of `rows`, sample by sample.
#[inline(always)]
fn filter_down<T: Copy + Into<i32>, const W: usize>(rows: [&[T; W]; 6]) -> [i32; W] {
    let mut out = [0; W];
    let [a, b, c, d, e, f] = rows;
    let samples = a.iter().zip(b).zip(c).zip(d).zip(e).zip(f);
    for (out, (((((&a, &b), &c), &d), &e), &f)) in out.iter_mut().zip(samples) {
        *out = taps(a.into(), b.into(), c.into(), d.into(), e.into(), f.into());
    }
    out
}

/// `(sums + 2^(BITS − 1)) >> BITS`, clipped to 8 bits.
#[inline(always)]
fn rounded<const W: usize, const BITS: u32>(sums: &[i32; W]) -> [u8; W] {
    sums.map(|v| ((v + (1 << (BITS - 1))) >> BITS).clamp(0, 255) as u8)
}

/// Fills `columns` samples, 8 or 16 or two more, of `rows` lines of `out` from column `first` on
/// with the plane `half` whose first sample, in column 0, is beside the picture's (`x`, `y`). The
/// rest of `out` stays as it is.
fn plane(
    window: &Window<'_>,
    half: Half,
    (x, y): (isize, isize),
    (first, columns, rows): (usize, usize, usize),
    out: &mut Plane,
) {
    let mut lines = [&[0; 32]; TAKEN];
    // The lines found once and the end of what is taken worked out once: one comparison a line.
    let held = window.luma_lines(x + first as isize - 2, y - 2, rows + 5);
    let held = held.and_then(|(held, at)| Some((held, at, at.checked_add(32)?)));
    let Some((held, at, end)) = held.filter(|_| rows + 5 <= TAKEN) else {
        return plane_at_end(window, half, (x, y), (first, columns, rows), out);
    };
    for (into, line) in lines.iter_mut().zip(held) {
        let Some(line) = line.get(at..end).and_then(<[u8]>::first_chunk) else {
            return plane_at_end(window, half, (x, y), (first, columns, rows), out);
        };
        *into = line;
    }
    let lines = lines.get(..rows + 5).unwrap_or_default();
    simd::half_from(simd::level(), half, lines, (first, columns), out);
}

/// [`plane`] by the end of the lines, where they have no room for registers.
#[cold]
fn plane_at_end(
    window: &Window<'_>,
    half: Half,
    (x, y): (isize, isize),
    (first, columns, rows): (usize, usize, usize),
    out: &mut Plane,
) {
    let mut lines = [[0; 32]; TAKEN];
    for (into, line) in lines.iter_mut().zip(y - 2..).take(rows + 5) {
        let held = window.luma_line(x + first as isize - 2, line);
        for (into, s) in into.iter_mut().zip(held) {
            *into = *s;
        }
    }
    let lines = lines.each_ref();
    let lines = lines.get(..rows + 5).unwrap_or_default();
    simd::half_from(simd::level(), half, lines, (first, columns), out);
}

/// Puts in `out` the prediction at a place `right` and `below` quarters of a sample from a whole
/// one, from the blocks `part` puts there: of whole samples or a plane's, so many right and below.
#[inline(always)]
fn quarter<const W: usize, const H: usize>(
    (right, below): (i16, i16),
    part: impl Fn(Option<Half>, usize, usize, &mut [[u8; W]; H]),
    out: &mut [[u8; W]; H],
) {
    let (b, h, j) = (Some(Half::Across), Some(Half::Down), Some(Half::Centre));
    let (past, under) = (usize::from(right == 3), usize::from(below == 3));
    // The mean of two blocks, the first made where it stays.
    type Of = (Option<Half>, usize, usize);
    let two = |first: Of, second: Of, out: &mut [[u8; W]; H]| {
        part(first.0, first.1, first.2, out);
        let mut other = [[0; W]; H];
        part(second.0, second.1, second.2, &mut other);
        mean_into(out, &other);
    };
    // Figure 8-4's places.
    match (right, below) {
        (0, 0) => part(None, 0, 0, out),
        (2, 0) => part(b, 0, 0, out),
        (0, 2) => part(h, 0, 0, out),
        (2, 2) => part(j, 0, 0, out),
        (_, 0) => two((b, 0, 0), (None, past, 0), out),
        (0, _) => two((h, 0, 0), (None, 0, under), out),
        (2, _) => two((j, 0, 0), (b, 0, under), out),
        (_, 2) => two((j, 0, 0), (h, past, 0), out),
        _ => two((b, 0, under), (h, past, 0), out),
    }
}

/// Puts in `out` the `W` × `H` block of `plane` from (`x`, `y`) on, zeros for what it hasn't.
#[inline(always)]
fn block<const W: usize, const H: usize>(
    plane: &Plane,
    (x, y): (usize, usize),
    out: &mut [[u8; W]; H],
) {
    let mut lines = plane.get(y..).unwrap_or_default().iter();
    for out in out {
        let line = lines.next().and_then(|line| line.get(x..)?.first_chunk());
        *out = line.copied().unwrap_or([0; W]);
    }
}

/// Puts in `out` the `W` × `H` whole samples from the picture's (`x`, `y`) on, zeros for a place
/// not held.
#[inline(always)]
fn whole<const W: usize, const H: usize>(
    window: &Window<'_>,
    (x, y): (isize, isize),
    out: &mut [[u8; W]; H],
) {
    match window.luma::<W, H>(x, y) {
        Some(rows) => {
            for (out, row) in out.iter_mut().zip(rows) {
                *out = *row;
            }
        }
        None => *out = [[0; W]; H],
    }
}

/// The luma block of `W` × `H` samples predicted by a vector to the picture's (`x`, `y`) and
/// `quarters`, each 0 to 3, past it.
pub(crate) fn luma<const W: usize, const H: usize>(
    window: &Window<'_>,
    (x, y): (isize, isize),
    [right, below]: Vector,
) -> [[u8; W]; H] {
    let mut out = [[0; W]; H];
    let part = |half, past: usize, under: usize, out: &mut [[u8; W]; H]| {
        let at = (x + past as isize, y + under as isize);
        match half {
            None => whole(window, at, out),
            Some(half) => {
                let mut made = [[0; SIDE]; SIDE];
                plane(window, half, at, (0, W, H), &mut made);
                block(&made, (0, 0), out);
            }
        }
    };
    quarter((right, below), part, &mut out);
    out
}

impl<'a> Halves<'a> {
    /// The samples around the block of `size` whose first sample is the picture's `start`.
    pub(crate) fn new(window: &'a Window<'a>, start: (isize, isize), size: (usize, usize)) -> Self {
        Self {
            window,
            start,
            size,
            planes: Default::default(),
        }
    }

    /// The prediction by a vector `dx`, `dy` quarter samples from the block's, each −3 to 3,
    /// of the `W` × `H` samples from (`x`, `y`) of the block.
    #[cfg(test)]
    pub(crate) fn at<const W: usize, const H: usize>(
        &self,
        at: (usize, usize),
        by: Vector,
    ) -> [[u8; W]; H] {
        let mut out = [[0; W]; H];
        self.put(at, by, &mut out);
        out
    }

    /// Puts in `out` the prediction by a vector `dx`, `dy` quarter samples from the block's, each
    /// −3 to 3, of the `W` × `H` samples from (`x`, `y`) of the block: made where it is wanted, as
    /// a search asks for one after another and keeps few.
    #[inline(always)]
    pub(crate) fn put<const W: usize, const H: usize>(
        &self,
        (x, y): (usize, usize),
        [dx, dy]: Vector,
        out: &mut [[u8; W]; H],
    ) {
        let (sx, sy) = self.start;
        // The place's whole sample, and where it is in a plane: one line and sample in.
        let (ox, oy) = (
            x as isize + isize::from(dx >> 2),
            y as isize + isize::from(dy >> 2),
        );
        let (px, py) = ((ox + 1) as usize, (oy + 1) as usize);
        let part = |half, past: usize, under: usize, out: &mut [[u8; W]; H]| {
            let Some(half) = half else {
                let at = (sx + ox + past as isize, sy + oy + under as isize);
                return whole(self.window, at, out);
            };
            let [across, down, centre] = &self.planes;
            let lazy = match half {
                Half::Across => across,
                Half::Down => down,
                Half::Centre => centre,
            };
            self.make(half, lazy, (px + past, px + past + W));
            // Nothing holds a plane while another is asked for, so it is always there to read.
            match lazy.plane.try_borrow() {
                Ok(made) => block(&made, (px + past, py + under), out),
                Err(_) => *out = [[0; W]; H],
            }
        };
        quarter((dx & 3, dy & 3), part, out);
    }
}

impl Halves<'_> {
    /// Sees that the columns from `wanted.0` up to `wanted.1`, 8 or 16 of them, of the plane
    /// `half` are made.
    ///
    /// A plane is made as wide as it is first asked for, whole registers of eight columns, and
    /// not the one or two columns more that a later vector may reach: most searches never do,
    /// and a column more costs eight. What is missing later is added eight columns at a time.
    fn make(&self, half: Half, lazy: &Lazy, wanted: (usize, usize)) {
        let (sx, sy) = self.start;
        let (width, height) = self.size;
        while let Some((first, columns)) = missing(lazy.made.get(), wanted, width + 2) {
            let Ok(mut made) = lazy.plane.try_borrow_mut() else {
                return;
            };
            let size = (first, columns, height + 2);
            plane(self.window, half, (sx - 1, sy - 1), size, &mut made);
            let (from, to) = lazy.made.get();
            let grown = if from == to {
                (first, first + columns)
            } else {
                (from.min(first), to.max(first + columns))
            };
            lazy.made.set(grown);
        }
    }
}

/// The columns to make next, as the first and how many, 8 or 16, of a plane `all` columns wide of
/// which those from `made.0` up to `made.1` are made, so that those from `wanted.0` up to
/// `wanted.1` are: none if they are, or if they aren't columns of the plane.
fn missing(
    (from, to): (usize, usize),
    (first, end): (usize, usize),
    all: usize,
) -> Option<(usize, usize)> {
    if first >= end || end > all {
        return None;
    }
    if from == to {
        // Nothing yet: what is wanted, if it is whole registers, or else all of it.
        let whole = matches!(end - first, 8 | 16);
        return Some(if whole {
            (first, end - first)
        } else {
            (0, all)
        });
    }
    // Eight columns that touch what is made, towards where the wanted ones begin or end; if that
    // doesn't reach them, the next eight are asked for after these.
    if first < from {
        Some((first.max(from.saturating_sub(8)), 8))
    } else if end > to {
        Some(((end - 8).min(to).min(all - 8), 8))
    } else {
        None
    }
}

/// [`half_twin`] for `columns` of the plane's samples, 8 or 16, which go to `out` from column
/// `first` on.
pub(crate) fn half_twin_from(
    half: Half,
    lines: &[Line<'_>],
    (first, columns): (usize, usize),
    out: &mut Plane,
) {
    let mut made = [[0; SIDE]; SIDE];
    half_twin(half, lines, &mut made);
    let rows = lines.len().saturating_sub(5);
    for (out, made) in out.iter_mut().zip(&made).take(rows) {
        let into = out.get_mut(first..).and_then(|out| out.get_mut(..columns));
        if let (Some(into), Some(made)) = (into, made.get(..columns)) {
            into.copy_from_slice(made);
        }
    }
}

/// Fills `out` with a plane from `lines`, five more than it has, in plain Rust.
pub(crate) fn half_twin(half: Half, lines: &[Line<'_>], out: &mut Plane) {
    let middle = |line: Line<'_>| -> [i16; SIDE] {
        let at = line.get(2..).and_then(<[u8]>::first_chunk::<SIDE>);
        at.map_or([0; SIDE], |s| s.map(i16::from))
    };
    let across = |line: Line<'_>| {
        let mut sums = [0i16; SIDE];
        for (sum, w) in sums.iter_mut().zip(line.windows(6)) {
            if let &[a, b, c, d, e, f] = w {
                let [a, b, c, d, e, f] = [a, b, c, d, e, f].map(i16::from);
                *sum = a + f - 5 * (b + e) + 20 * (c + d);
            }
        }
        sums
    };
    for (out, lines) in out.iter_mut().zip(lines.windows(6)) {
        let Some(lines) = lines.first_chunk::<6>() else {
            break;
        };
        let [_, _, line, ..] = lines;
        *out = match half {
            Half::Across => rounded::<SIDE, 5>(&across(line).map(i32::from)),
            Half::Down => rounded::<SIDE, 5>(&filter_down(lines.map(middle).each_ref())),
            Half::Centre => rounded::<SIDE, 10>(&filter_down(lines.map(across).each_ref())),
        };
    }
}

/// A chroma block of `W` × `H` samples of plane `plane` predicted (8.4.2.2.2) for luma vector
/// `mv`, its first sample at (`x`, `y`) of the plane.
pub(crate) fn chroma<const W: usize, const H: usize>(
    from: &Window,
    plane: usize,
    (x, y): (usize, usize),
    mv: Vector,
) -> [[u8; W]; H] {
    let [mx, my] = mv.map(i32::from);
    let (fx, fy) = ((mx & 7) as u16, (my & 7) as u16);
    let x = x as isize + (mx >> 3) as isize;
    let mut lines = y as isize + (my >> 3) as isize..;
    // A line's samples and the ones right of them, weighted across.
    let mut next = || {
        let mut out = [0u16; W];
        let line = lines.next().map_or(&[][..], |y| from.chroma(plane, x, y));
        if let Some(line) = line.get(..W + 1) {
            for (out, pair) in out.iter_mut().zip(line.windows(2)) {
                if let &[a, b] = pair {
                    *out = (8 - fx) * u16::from(a) + fx * u16::from(b);
                }
            }
        }
        out
    };
    let mut above = next();
    let mut out = [[0; W]; H];
    for out in &mut out {
        let below = next();
        for ((out, &a), &b) in out.iter_mut().zip(&above).zip(&below) {
            *out = (((8 - fy) * a + fy * b + 32) >> 6) as u8;
        }
        above = below;
    }
    out
}

#[cfg(test)]
mod tests;
