//! The picture to encode, in a buffer of the encoder's or where something else holds it.

use std::sync::Arc;

use crate::plane::Samples;

/// How Cb and Cr lie behind a picture's luma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Chroma {
    /// In turns, `width` samples a line, as NV12 has them.
    #[default]
    Pairs,
    /// All of Cb, then all of Cr, half as many samples a line, as I420 has them.
    Planes,
}

/// A picture that something else holds as well, such as the decoder that predicts from it, and
/// that stays as it is until all have let go of it.
pub trait Shared: std::fmt::Debug + Send + Sync {
    /// The samples of luma (`plane` 0), Cb (1) or Cr (2) from the picture's first on, and how many
    /// it is from one line to the next.
    fn plane(&self, plane: usize) -> (&[u8], usize);
}

/// A picture to encode.
#[derive(Debug)]
pub(crate) enum Source {
    /// Its lines without padding: luma, `width` samples a line and so many in all, then Cb and Cr.
    Own {
        samples: Vec<u8>,
        chroma: Chroma,
        luma: usize,
        width: usize,
    },
    /// Of this width and height, read where it lies.
    Shared(Arc<dyn Shared>, [usize; 2]),
}

/// Lines of `width` samples, each `stride` after the one before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lines<'s> {
    samples: &'s [u8],
    stride: usize,
    width: usize,
    count: usize,
}

/// A [`Source`]'s samples where they lie.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Planes<'s> {
    pub(crate) luma: Lines<'s>,
    chroma: Colour<'s>,
}

/// Its Cb and Cr, in turns or each alone.
#[derive(Debug, Clone, Copy)]
enum Colour<'s> {
    Pairs(Lines<'s>),
    Planes([Lines<'s>; 2]),
}

impl Source {
    /// One of the planes `y` and `c`, which is as NV12 has it.
    #[cfg(test)]
    pub(crate) fn of(y: &[u8], c: &[u8], width: usize) -> Self {
        Self::Own {
            samples: [y, c].concat(),
            chroma: Chroma::Pairs,
            luma: y.len(),
            width,
        }
    }

    /// Whether a picture shared has all the lines of its size.
    pub(crate) fn whole(&self) -> bool {
        let Self::Shared(_, [_, height]) = self else {
            return true;
        };
        let Planes { luma, chroma } = self.planes();
        let has = |lines: Lines<'_>, count| lines.count == count && lines.at(count - 1).is_some();
        let chroma = match chroma {
            Colour::Planes(planes) => planes.iter().all(|&plane| has(plane, height / 2)),
            Colour::Pairs(_) => false,
        };
        has(luma, *height) && chroma
    }

    /// Where its samples lie.
    pub(crate) fn planes(&self) -> Planes<'_> {
        match self {
            Self::Own {
                samples,
                chroma,
                luma,
                width,
            } => {
                let (luma, rest) = samples.split_at_checked(*luma).unwrap_or_default();
                Planes {
                    luma: Lines::packed(luma, *width),
                    chroma: match chroma {
                        Chroma::Pairs => Colour::Pairs(Lines::packed(rest, *width)),
                        Chroma::Planes => {
                            let (u, v) = rest.split_at(rest.len() / 2);
                            Colour::Planes([u, v].map(|c| Lines::packed(c, width / 2)))
                        }
                    },
                }
            }
            Self::Shared(picture, [width, height]) => {
                let plane = |plane: usize| {
                    let (samples, stride) = picture.plane(plane);
                    let part = if plane == 0 { 1 } else { 2 };
                    Lines {
                        samples,
                        stride,
                        width: width / part,
                        count: height / part,
                    }
                };
                Planes {
                    luma: plane(0),
                    chroma: Colour::Planes([plane(1), plane(2)]),
                }
            }
        }
    }

    /// The buffer it was in, if it is one of its own.
    pub(crate) fn take(&mut self) -> Option<Vec<u8>> {
        match self {
            Self::Own { samples, .. } => Some(std::mem::take(samples)),
            Self::Shared(..) => None,
        }
    }
}

impl<'s> Lines<'s> {
    fn packed(samples: &'s [u8], width: usize) -> Self {
        Self {
            samples,
            stride: width,
            width,
            count: samples.len() / width.max(1),
        }
    }

    /// Line `y`, if it is all there.
    #[inline(always)]
    fn at(&self, y: usize) -> Option<&'s [u8]> {
        let start = y * self.stride;
        self.samples.get(start..start + self.width)
    }

    /// Line `y`, the last one's again past the bottom.
    #[inline(always)]
    pub(crate) fn line(&self, y: usize) -> &'s [u8] {
        self.at(y.min(self.count.max(1) - 1)).unwrap_or_default()
    }
}

impl Planes<'_> {
    /// The luma of macroblock (`column`, `row`), as [`Planes::macroblock`] has it.
    pub(crate) fn luma(&self, column: usize, row: usize) -> [[u8; 16]; 16] {
        clipped(&self.luma, (16 * column, 16 * row), 1)
    }

    /// Macroblock (`column`, `row`), its samples past the picture's edges repeating the last
    /// ones inside.
    pub(crate) fn macroblock(&self, column: usize, row: usize) -> Samples {
        let y = self.luma(column, row);
        let c = match &self.chroma {
            Colour::Pairs(pairs) => apart(&clipped(pairs, (16 * column, 8 * row), 2)),
            Colour::Planes(planes) => planes
                .each_ref()
                .map(|plane| clipped(plane, (8 * column, 8 * row), 1)),
        };
        Samples { y, c }
    }
}

/// The Cb and the Cr of `pairs` of them.
#[inline(always)]
fn apart(pairs: &[[u8; 16]; 8]) -> [[[u8; 8]; 8]; 2] {
    let mut c = [[[0; 8]; 8]; 2];
    let [u, v] = &mut c;
    for ((pairs, u), v) in pairs.iter().zip(u).zip(v) {
        let mut wide = [0u16; 8];
        for (wide, &pair) in wide.iter_mut().zip(pairs.as_chunks::<2>().0) {
            *wide = u16::from_le_bytes(pair);
        }
        *u = wide.map(|pair| pair as u8);
        *v = wide.map(|pair| (pair >> 8) as u8);
    }
    c
}

/// `N` lines of `W` bytes from column `x`, line `y` of `plane`, past its edges repeating the
/// last `unit` bytes of a line and the last line.
#[inline(always)]
fn clipped<const W: usize, const N: usize>(
    plane: &Lines<'_>,
    (x, y): (usize, usize),
    unit: usize,
) -> [[u8; W]; N] {
    let width = plane.width;
    let mut out = [[0; W]; N];
    for (i, out) in out.iter_mut().enumerate() {
        let line = plane.line(y + i);
        if let Some(whole) = line.get(x..x + W) {
            out.copy_from_slice(whole);
            continue;
        }
        for (i, out) in out.iter_mut().enumerate() {
            let at = x + i;
            let at = if at < width {
                at
            } else {
                width - unit + i % unit
            };
            *out = line.get(at).copied().unwrap_or(0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_macroblocks_repeat_the_last_samples() {
        let (width, height) = (18, 20);
        let y: Vec<u8> = (0..width * height).map(|i| (i * 7 % 251) as u8).collect();
        let c: Vec<u8> = (0..width * height / 2)
            .map(|i| (i * 11 % 253) as u8)
            .collect();
        let s = Source::of(&y, &c, width);
        let mb = s.planes().macroblock(1, 1);
        for (j, i) in (0..16).flat_map(|j| (0..16).map(move |i| (j, i))) {
            let (x, line) = ((16 + i).min(17), (16 + j).min(19));
            assert_eq!(mb.y[j][i], y[line * width + x]);
        }
        for (j, i) in (0..8).flat_map(|j| (0..8).map(move |i| (j, i))) {
            let (x, line) = ((8 + i).min(8), (8 + j).min(9));
            assert_eq!(mb.c[0][j][i], c[line * width + 2 * x]);
            assert_eq!(mb.c[1][j][i], c[line * width + 2 * x + 1]);
        }
        // The same picture with Cb and Cr apart, and shared, its lines further from each other.
        let [u, v] = [0, 1].map(|n| c.iter().skip(n).step_by(2).copied().collect::<Vec<_>>());
        let apart = Source::Own {
            samples: [&y[..], &u, &v].concat(),
            chroma: Chroma::Planes,
            luma: y.len(),
            width,
        };
        let shared = Source::Shared(Arc::new(Padded::new([&y, &u, &v], width)), [width, height]);
        assert!(shared.whole());
        for at in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let of = |s: &Source| s.planes().macroblock(at.0, at.1);
            let want = of(&s);
            for other in [&apart, &shared] {
                let got = of(other);
                assert_eq!((got.y, got.c), (want.y, want.c), "{at:?}");
            }
        }
    }

    /// Planes whose lines have five samples more than the picture.
    #[derive(Debug)]
    struct Padded([(Vec<u8>, usize); 3]);

    impl Padded {
        fn new([y, u, v]: [&[u8]; 3], width: usize) -> Self {
            Self(
                [(y, width), (u, width / 2), (v, width / 2)].map(|(plane, width)| {
                    let lines = plane
                        .chunks(width)
                        .flat_map(|line| [line, &[99; 5]].concat());
                    (lines.collect(), width + 5)
                }),
            )
        }
    }

    impl Shared for Padded {
        fn plane(&self, plane: usize) -> (&[u8], usize) {
            let (samples, stride) = &self.0[plane];
            (samples, *stride)
        }
    }

    #[test]
    fn a_shared_picture_short_of_a_line_is_not_whole() {
        let (y, c) = ([7; 16 * 8], [8; 8 * 4]);
        let whole =
            |planes: [&[u8]; 3]| Source::Shared(Arc::new(Padded::new(planes, 16)), [16, 8]).whole();
        assert!(whole([&y, &c, &c]));
        assert!(!whole([&y[16..], &c, &c]));
        assert!(!whole([&y, &c[8..], &c]));
        assert!(!whole([&y, &c, &c[8..]]));
        assert!(!whole([&y, &c, &[]]));
    }
}
