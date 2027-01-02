//! How pictures lie in memory, and their lines.

use crate::{Near, Shape};

/// A plane of a picture of 8 bits where it lies, as its two fields: each every other line of it, the
/// top field's first. They may be of one buffer or of two.
#[derive(Debug, Clone, Copy, Default)]
pub struct Fields<'a> {
    /// The samples of each, from its first line on.
    pub samples: [&'a [u8]; 2],
    /// How many samples it is from one line of a field to its next.
    pub stride: usize,
}

/// A picture of 8 bits read where it lies, such as a decoder's own, and not out of a copy of it.
#[derive(Debug, Clone, Copy)]
pub struct Lying<'a> {
    /// The width and height in luma samples.
    pub size: [u32; 2],
    /// Luma, Cb and Cr, the last two half as wide and high, rounded up.
    pub planes: [Fields<'a>; 3],
}

impl<'a> Lying<'a> {
    /// Line `y` of luma (`plane` 0), Cb (1) or Cr (2); none where the picture has no such line.
    pub fn line(&self, plane: usize, y: usize) -> Option<&'a [u8]> {
        let [w, h] = self.size.map(|side| side as usize);
        let [wide, high] = match plane {
            0 => [w, h],
            _ => [w.div_ceil(2), h.div_ceil(2)],
        };
        let Fields { samples, stride } = self.planes.get(plane).filter(|_| y < high)?;
        let field = samples.get(y % 2)?;
        field.get(y / 2 * stride..)?.get(..wide)
    }
}

/// A plane whose lines go on above and below it: mirrored, so that each field's stay its own.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mirrored<'a, S> {
    fields: [&'a [S]; 2],
    stride: usize,
    pub(crate) wide: usize,
    /// Two lines at least, or only ever asked for the one it has.
    pub(crate) high: usize,
}

impl<'a, S> Mirrored<'a, S> {
    /// A plane whose lines follow one another.
    pub(crate) fn packed(samples: &'a [S], [wide, high]: [usize; 2]) -> Self {
        Self {
            fields: [samples, samples.get(wide..).unwrap_or(&[])],
            stride: 2 * wide,
            wide,
            high,
        }
    }

    pub(crate) fn line(&self, y: isize) -> &'a [S] {
        let last = self.high as isize - 1;
        let mut y = y;
        // Lines are asked for three past the edge at most, which two lines mirror twice.
        while y < 0 || y > last {
            y = if y < 0 { -y } else { 2 * last - y };
        }
        let [even, odd] = self.fields;
        let field = if y % 2 == 0 { even } else { odd };
        let start = y as usize / 2 * self.stride;
        field.get(start..start + self.wide).unwrap_or(&[])
    }
}

impl<'a> Mirrored<'a, u8> {
    /// `plane`, if each of its lines is there.
    fn lying(plane: &Fields<'a>, [wide, high]: [usize; 2]) -> Option<Self> {
        let Fields { samples, stride } = *plane;
        let holds = |field: &[u8], lines: usize| match lines.checked_sub(1) {
            None => true,
            Some(last) => last
                .checked_mul(stride)
                .and_then(|at| at.checked_add(wide))
                .is_some_and(|end| end <= field.len()),
        };
        let [even, odd] = samples;
        (holds(even, high.div_ceil(2)) && holds(odd, high / 2)).then_some(Self {
            fields: samples,
            stride,
            wide,
            high,
        })
    }
}

/// A plane of a picture, and the same of the one near it.
pub(crate) type Pair<'a, S> = (Mirrored<'a, S>, Near<Mirrored<'a, S>>);

/// The planes of a picture.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Planes<'a, S> {
    /// Luma, Cb and Cr; or luma, both in turns, and nothing.
    pub(crate) each: [Mirrored<'a, S>; 3],
    /// Whether Cb and Cr are in turns.
    pub(crate) pairs: bool,
}

impl<'a, S> Planes<'a, S> {
    /// Those of a picture of `shape` in `samples`, which has all of them.
    pub(crate) fn packed(shape: Shape, samples: &'a [S]) -> Self {
        let [w, h] = shape.size.map(|side| side as usize);
        let (luma, chroma) = samples.split_at_checked(w * h).unwrap_or((samples, &[]));
        Self {
            each: [
                Mirrored::packed(luma, [w, h]),
                Mirrored::packed(chroma, [2 * w.div_ceil(2), h.div_ceil(2)]),
                Mirrored::packed(&[], [0, 0]),
            ],
            pairs: true,
        }
    }
}

impl<'a, S: Copy> Planes<'a, S> {
    /// Plane `n` of them, of the three there are.
    pub(crate) fn plane(&self, n: usize) -> Mirrored<'a, S> {
        let [luma, cb, cr] = self.each;
        match n {
            0 => luma,
            1 => cb,
            _ => cr,
        }
    }
}

impl<'a> Planes<'a, u8> {
    /// Those of `picture`, if each line of them is there.
    pub(crate) fn lying(picture: &Lying<'a>) -> Option<Self> {
        let [w, h] = picture.size.map(|side| side as usize);
        let [luma, cb, cr] = &picture.planes;
        let half = [w.div_ceil(2), h.div_ceil(2)];
        Some(Self {
            each: [
                Mirrored::lying(luma, [w, h])?,
                Mirrored::lying(cb, half)?,
                Mirrored::lying(cr, half)?,
            ],
            pairs: false,
        })
    }
}
