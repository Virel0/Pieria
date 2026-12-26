//! Fractional sample interpolation (ITU-T H.265, 8.5.3.3.3): the 8-tap luma and 4-tap chroma
//! filters across, down, and across then down, into 14-bit predictions.

use crate::plane::{Sample, lines};
use crate::simd;

/// A filter's taps: eight for luma, four for chroma.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Taps {
    Eight([i16; 8]),
    Four([i16; 4]),
}

impl Taps {
    /// The taps of `filter`, which has four in the middle of eight if the others are 0.
    pub(crate) const fn of(&[a, b, c, d, e, f, g, h]: &[i32; 8]) -> Self {
        let taps = [
            a as i16, b as i16, c as i16, d as i16, e as i16, f as i16, g as i16, h as i16,
        ];
        match taps {
            [0, 0, a, b, c, d, 0, 0] => Self::Four([a, b, c, d]),
            _ => Self::Eight(taps),
        }
    }

    /// How many samples before a place the filter for it reads.
    pub(crate) fn before(&self) -> usize {
        match self {
            Self::Eight(_) => 3,
            Self::Four(_) => 1,
        }
    }

    /// How many samples the filter reads besides the place's own.
    pub(crate) fn around(&self) -> usize {
        match self {
            Self::Eight(_) => 7,
            Self::Four(_) => 3,
        }
    }
}

/// Samples to interpolate from: `at` is where the first sample any filter reads for the block's
/// first sample lies among `data`, whose lines are `stride` apart.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a, S> {
    pub(crate) data: &'a [S],
    pub(crate) at: usize,
    pub(crate) stride: usize,
}

impl<'a, S> Source<'a, S> {
    /// The samples from place `x` of line `y` on.
    #[inline(always)]
    pub(crate) fn from(&self, y: usize, x: usize) -> &'a [S] {
        let at = self.at + y * self.stride + x;
        self.data.get(at..).unwrap_or_default()
    }
}

/// Runs `$body` with `$t` the array of the taps in `$taps`.
macro_rules! with_taps {
    ($taps:expr, $t:ident => $body:expr) => {
        match $taps {
            Taps::Eight($t) => $body,
            Taps::Four($t) => $body,
        }
    };
}

/// Interpolates a block of `w` by `h` samples from `src` into `out`, a line after another,
/// with the filters `fx` across and `fy` down where it has them; `rows` is room for the lines
/// the second of two filters reads.
pub(crate) fn block<S: Sample>(
    src: Source<'_, S>,
    [w, h]: [usize; 2],
    [fx, fy]: [Option<Taps>; 2],
    bit_depth: u32,
    out: &mut [i16],
    rows: &mut [i16],
) {
    let shift1 = bit_depth - 8;
    match (fx, fy) {
        (None, None) => whole(src, w, h, 14 - bit_depth, out),
        (Some(fx), None) => with_taps!(&fx, t => S::across(src, [w, h], t, shift1, out)),
        (None, Some(fy)) => with_taps!(&fy, t => S::down(src, [w, h], t, shift1, out)),
        (Some(fx), Some(fy)) => {
            let count = h + fy.around();
            with_taps!(&fx, t => S::across(src, [w, count], t, shift1, rows));
            let rows = Source {
                data: &*rows,
                at: 0,
                stride: w,
            };
            with_taps!(&fy, t => simd::down_again(rows, [w, h], t, out));
        }
    }
}

/// Filters across. The twin of [`simd::across_words`] and [`simd::across_bytes`].
pub(crate) fn across<S: Sample, const N: usize>(
    src: Source<'_, S>,
    [w, h]: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    let from = lines(src.data, src.at, src.stride, w + N - 1);
    for (out, line) in out.chunks_exact_mut(w).zip(from).take(h) {
        for (o, near) in out.iter_mut().zip(line.array_windows::<N>()) {
            *o = S::filter(near, taps, shift);
        }
    }
}

/// Runs `$strip::<.., L>(x)` for strips of 16, 8, 4 and 2 columns that make up `$w`, which is
/// even: a strip's width is known as the code is compiled, so its loops become vectors with
/// nothing left over.
macro_rules! strips {
    ($w:expr, $x:ident, $l:ident => $strip:expr) => {{
        let mut $x = 0;
        while $w - $x >= 16 {
            const $l: usize = 16;
            $strip;
            $x += 16;
        }
        if $w - $x >= 8 {
            const $l: usize = 8;
            $strip;
            $x += 8;
        }
        if $w - $x >= 4 {
            const $l: usize = 4;
            $strip;
            $x += 4;
        }
        if $w - $x >= 2 {
            const $l: usize = 2;
            $strip;
        }
    }};
}

#[cfg(target_arch = "x86_64")]
pub(crate) use strips;

/// Samples at whole places: shifted up to 14 bits.
fn whole<S: Sample>(src: Source<'_, S>, w: usize, h: usize, up: u32, out: &mut [i16]) {
    strips!(w, x, L => for (y, out) in out.chunks_exact_mut(w).take(h).enumerate() {
        let from = src.from(y, x).first_chunk::<L>();
        let out = out.get_mut(x..).and_then(|o| o.first_chunk_mut::<L>());
        if let (Some(from), Some(out)) = (from, out) {
            *out = from.map(|s| s.short() << up);
        }
    });
}

/// Filters down. The twin of [`simd::down_words`] and [`simd::down_bytes`].
pub(crate) fn down<S: Sample, const N: usize>(
    src: Source<'_, S>,
    [w, h]: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    strips!(w, x, L => down_strip::<S, N, L>(src, x, taps, shift, out.chunks_exact_mut(w).take(h)));
}

/// The `L` columns from `x` on of [`down`].
#[inline(always)]
fn down_strip<'a, S: Sample, const N: usize, const L: usize>(
    src: Source<'_, S>,
    x: usize,
    taps: &[i16; N],
    shift: u32,
    out: impl Iterator<Item = &'a mut [i16]>,
) {
    for (y, out) in out.enumerate() {
        let mut sums = [S::Sum::default(); L];
        for (k, &tap) in taps.iter().enumerate() {
            if let Some(line) = src.from(y + k, x).first_chunk::<L>() {
                S::gather(&mut sums, line, tap);
            }
        }
        if let Some(out) = out.get_mut(x..).and_then(|o| o.first_chunk_mut::<L>()) {
            *out = sums.map(|sum| S::settle(sum, shift));
        }
    }
}

/// Filters down lines another filter left, 14 bits already. The twin of
/// [`simd::down_again`].
pub(crate) fn down_again<const N: usize>(
    src: Source<'_, i16>,
    [w, h]: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    strips!(w, x, L => again_strip::<N, L>(src, x, taps, out.chunks_exact_mut(w).take(h)));
}

/// The `L` columns from `x` on of [`down_again`].
#[inline(always)]
fn again_strip<'a, const N: usize, const L: usize>(
    src: Source<'_, i16>,
    x: usize,
    taps: &[i16; N],
    out: impl Iterator<Item = &'a mut [i16]>,
) {
    for (y, out) in out.enumerate() {
        let mut sums = [0i32; L];
        for (k, &tap) in taps.iter().enumerate() {
            if let Some(line) = src.from(y + k, x).first_chunk::<L>() {
                for (sum, &v) in sums.iter_mut().zip(line) {
                    *sum += i32::from(v) * i32::from(tap);
                }
            }
        }
        if let Some(out) = out.get_mut(x..).and_then(|o| o.first_chunk_mut::<L>()) {
            *out = sums.map(|sum| (sum >> 6) as i16);
        }
    }
}
