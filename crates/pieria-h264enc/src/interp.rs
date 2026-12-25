//! Inter prediction samples (ITU-T H.264, 8.4.2.2): luma at quarter samples, made from the
//! samples at whole and half places around a block, and chroma at eighth samples.

use crate::mb::Vector;
use crate::pixels::mean;
use crate::plane::Window;
use crate::simd;

/// Lines and samples a [`Halves`] holds past a block of 16: one before it and one after.
const SIDE: usize = 18;

/// Samples a [`Halves`] takes of each line, for the filter's sake, and of those the ones from
/// its block's first on, whatever the block's width.
pub(crate) const TAKEN: usize = SIDE + 5;
pub(crate) const AFTER: usize = TAKEN - 3;

/// The lines a [`Halves`] is made from, its block's first sample three lines down and three
/// samples in, each with room past its samples for registers.
pub(crate) type Lines = [[u8; 32]; TAKEN];

/// The samples at whole and half places around a block at a whole place, from one sample
/// before it each way to one after: at line `y + 1`, sample `x + 1`, of
/// - `whole` the sample G at (x, y) of the block,
/// - `across` b, half a sample right of it,
/// - `down` h, half a sample below it, and
/// - `centre` j, half a sample both ways.
///
/// Every quarter sample is one of these or the mean of two (table 8-12's formulas), so every
/// vector within three quarters of a sample of the block's is predicted from them.
///
/// Of a block of `width` × `height` they hold the first `width + 2` samples of the first
/// `height + 2` lines. The others mean nothing.
pub(crate) struct Halves {
    pub(crate) whole: [[u8; SIDE]; SIDE],
    pub(crate) across: [[u8; SIDE]; SIDE],
    pub(crate) down: [[u8; SIDE]; SIDE],
    pub(crate) centre: [[u8; SIDE]; SIDE],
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

impl Halves {
    /// The samples around the block of `width` × `height`, 8 or 16 each, whose first sample is
    /// the picture's (`x`, `y`).
    pub(crate) fn new(from: &Window, (x, y): (isize, isize), size: (usize, usize)) -> Self {
        let mut lines = [[0; 32]; TAKEN];
        for (into, line) in lines.iter_mut().zip(y - 3..).take(size.1 + 7) {
            if let Some([line]) = from.luma::<TAKEN, 1>(x - 3, line)
                && let Some(into) = into.first_chunk_mut()
            {
                *into = *line;
            }
        }
        let mut out = Self::NONE;
        simd::halves(simd::level(), &lines, size, &mut out);
        out
    }

    /// Samples of 0.
    pub(crate) const NONE: Self = Self {
        whole: [[0; SIDE]; SIDE],
        across: [[0; SIDE]; SIDE],
        down: [[0; SIDE]; SIDE],
        centre: [[0; SIDE]; SIDE],
    };

    /// The prediction by a vector `dx`, `dy` quarter samples from the block's, each −3 to 3,
    /// of the `W` × `H` samples from (`x`, `y`) of the block.
    #[inline(always)]
    pub(crate) fn at<const W: usize, const H: usize>(
        &self,
        (x, y): (usize, usize),
        [dx, dy]: Vector,
    ) -> [[u8; W]; H] {
        // The place's whole sample, one line and sample in, and what is past it.
        let base = |d: i16, at: usize| (at as isize + 1 + isize::from(d >> 2)) as usize;
        let (x, y) = (base(dx, x), base(dy, y));
        let part = |plane: &[[u8; SIDE]; SIDE], right: usize, below: usize| {
            let mut out = [[0; W]; H];
            let lines = plane.get(y + below..).unwrap_or_default();
            for (out, line) in out.iter_mut().zip(lines) {
                if let Some(s) = line.get(x + right..).and_then(<[u8]>::first_chunk::<W>) {
                    *out = *s;
                }
            }
            out
        };
        let (g, b, h, j) = (&self.whole, &self.across, &self.down, &self.centre);
        // Figure 8-4's places by how far right and down, in quarters.
        match (dx & 3, dy & 3) {
            (0, 0) => part(g, 0, 0),
            (2, 0) => part(b, 0, 0),
            (0, 2) => part(h, 0, 0),
            (2, 2) => part(j, 0, 0),
            (right, 0) => mean(part(b, 0, 0), &part(g, usize::from(right == 3), 0)),
            (0, below) => mean(part(h, 0, 0), &part(g, 0, usize::from(below == 3))),
            (2, below) => mean(part(j, 0, 0), &part(b, 0, usize::from(below == 3))),
            (right, 2) => mean(part(j, 0, 0), &part(h, usize::from(right == 3), 0)),
            (right, below) => mean(
                part(b, 0, usize::from(below == 3)),
                &part(h, usize::from(right == 3), 0),
            ),
        }
    }
}

/// Fills `out` with the samples around a block of `height` lines from `lines`, in plain Rust.
pub(crate) fn fill_twin(lines: &Lines, height: usize, out: &mut Halves) {
    // Each line's sums across, for `across` and, filtered down, `centre`.
    let sums = lines.map(|line| {
        let mut sums = [0i16; SIDE];
        for (sum, w) in sums.iter_mut().zip(line.windows(6)) {
            if let &[a, b, c, d, e, f] = w {
                let [a, b, c, d, e, f] = [a, b, c, d, e, f].map(i16::from);
                *sum = a + f - 5 * (b + e) + 20 * (c + d);
            }
        }
        sums
    });
    let middle = |line: &[u8; 32]| -> [u8; SIDE] {
        let at = line.get(2..).and_then(<[u8]>::first_chunk::<SIDE>);
        at.copied().unwrap_or([0; SIDE])
    };
    let six = lines.windows(6).zip(sums.windows(6)).take(height + 2);
    let whole = out.whole.iter_mut().zip(&mut out.across);
    let half = out.down.iter_mut().zip(&mut out.centre);
    for (((whole, across), (down, centre)), (l, s)) in whole.zip(half).zip(six) {
        let (Some(l), Some(s)) = (l.first_chunk::<6>(), s.first_chunk::<6>()) else {
            break;
        };
        let [_, _, line, ..] = l;
        let [_, _, sum, ..] = s;
        *whole = middle(line);
        *across = rounded::<SIDE, 5>(&sum.map(i32::from));
        let l = l.map(|line| middle(&line));
        *down = rounded::<SIDE, 5>(&filter_down(l.each_ref()));
        *centre = rounded::<SIDE, 10>(&filter_down(s.each_ref()));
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
