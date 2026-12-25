//! A decoded frame: its planes, and what later frames read of it.

use std::sync::Arc;

use pieria_core::{Error, Limits};

use crate::plane::{Lines, Plane, Sample};
use crate::pool::Pools;
use crate::shared::Filled;

/// A frame's samples, held as `T`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Picture<T: Copy = u16> {
    /// Y, U and V. Each is held out to the next 64 luma samples past the frame, as blocks
    /// reach that far; a monochrome frame's chroma planes are empty.
    pub(crate) planes: [Plane<T>; 3],
    /// The frame's size in luma samples: `UpscaledWidth` (the width the planes hold once
    /// superres has run) and `FrameHeight`.
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
    pub(crate) monochrome: bool,
}

#[cfg(test)]
impl Picture {
    /// [`Picture::of`] in 16 bits, whatever the bit depth.
    pub(crate) fn new(
        width: usize,
        height: usize,
        bit_depth: u32,
        monochrome: bool,
        limits: &Limits,
    ) -> Result<Self, Error> {
        Self::of(width, height, bit_depth, monochrome, limits)
    }
}

/// The size luma and chroma planes of a picture of `width` by `height` luma samples are held
/// at: out to the next 64 luma samples.
pub(crate) fn held(width: usize, height: usize, monochrome: bool) -> [[usize; 2]; 2] {
    let luma = [width, height].map(|n| n.next_multiple_of(64));
    [luma, luma.map(|n| if monochrome { 0 } else { n / 2 })]
}

impl<T: Sample> Picture<T> {
    /// A picture of `width` by `height` luma samples, 4:2:0 or monochrome, within `limits`.
    pub(crate) fn of(
        width: usize,
        height: usize,
        bit_depth: u32,
        monochrome: bool,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let [luma, chroma] = held(width, height, monochrome);
        let grey = T::new(1 << (bit_depth - 1));
        Ok(Self {
            planes: [
                Plane::of(luma[0], luma[1], grey, limits)?,
                Plane::of(chroma[0], chroma[1], grey, limits)?,
                Plane::of(chroma[0], chroma[1], grey, limits)?,
            ],
            width,
            height,
            bit_depth,
            monochrome,
        })
    }

    /// A picture as [`Picture::of`] makes, but for its samples, which are whatever they are.
    pub(crate) fn pooled(
        [width, height]: [usize; 2],
        bit_depth: u32,
        monochrome: bool,
        limits: &Limits,
        pools: &Pools,
    ) -> Result<Self, Error> {
        let [luma, chroma] = held(width, height, monochrome);
        Ok(Self {
            planes: [
                Plane::pooled(luma[0], luma[1], limits, pools)?,
                Plane::pooled(chroma[0], chroma[1], limits, pools)?,
                Plane::pooled(chroma[0], chroma[1], limits, pools)?,
            ],
            width,
            height,
            bit_depth,
            monochrome,
        })
    }

    /// Its planes, for others to read what is final of them.
    pub(crate) fn shared(&self) -> [Arc<Filled<T>>; 3] {
        self.planes.each_ref().map(|plane| plane.data.shared())
    }

    /// Makes the first `lines` luma lines and chroma's beside them final ([`Plane::publish`]);
    /// to the last line held, once they reach the picture's end.
    pub(crate) fn publish(&mut self, lines: usize) {
        for (plane, held) in self.planes.iter_mut().enumerate() {
            held.publish(if lines >= self.height {
                held.height
            } else {
                lines >> usize::from(plane > 0)
            });
        }
    }

    /// Cuts the picture into bands of `lines` luma lines with chroma's beside them
    /// ([`Plane::bands`]), and is left with no line.
    pub(crate) fn bands(&mut self, lines: usize, limits: &Limits) -> Result<Vec<Self>, Error> {
        let [luma, u, v] = &mut self.planes;
        let luma = luma.bands(lines, limits)?;
        let mut chroma =
            [u.bands(lines / 2, limits)?, v.bands(lines / 2, limits)?].map(Vec::into_iter);
        let (width, height) = (self.width, self.height);
        let (bit_depth, monochrome) = (self.bit_depth, self.monochrome);
        let bands = luma.into_iter().map(|luma| {
            let [u, v] = chroma
                .each_mut()
                .map(|bands| bands.next().unwrap_or_default());
            Self {
                planes: [luma, u, v],
                width,
                height,
                bit_depth,
                monochrome,
            }
        });
        Ok(bands.collect())
    }

    /// Takes back `band`, the next of its bands in order. Says whether it was.
    pub(crate) fn join(&mut self, band: Self) -> bool {
        let planes = self.planes.iter_mut().zip(band.planes);
        planes.fold(true, |all, (to, band)| to.join(band) && all)
    }

    /// Hands the band below what this band's last line holds before luma sample `end`, with
    /// chroma's beside it ([`Plane::hand_down`]).
    pub(crate) fn hand_down(&mut self, end: usize) {
        for (plane, held) in self.planes.iter_mut().enumerate() {
            held.hand_down(end.div_ceil(1 + usize::from(plane > 0)));
        }
    }

    /// A copy of the picture, counted against `limits` as a new one is.
    #[cfg(test)]
    pub(crate) fn clone_within(&self, limits: &Limits) -> Result<Self, Error> {
        let (size, pools) = ([self.width, self.height], Pools::default());
        let mut copy = Self::pooled(size, self.bit_depth, self.monochrome, limits, &pools)?;
        for (to, from) in copy.planes.iter_mut().zip(&self.view().planes) {
            let samples = to.data.iter_mut().zip(from.data);
            samples.for_each(|(to, &s)| *to = s);
        }
        Ok(copy)
    }

    /// The picture to read.
    pub(crate) fn view(&self) -> View<'_, T> {
        View {
            planes: self.planes.each_ref().map(Plane::lines),
            width: self.width,
            height: self.height,
            bit_depth: self.bit_depth,
            monochrome: self.monochrome,
        }
    }
}

/// A [`Picture`] to read, as far as its lines are there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View<'a, T> {
    pub(crate) planes: [Lines<'a, T>; 3],
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) bit_depth: u32,
    pub(crate) monochrome: bool,
}

/// What holds bytes at 8 bits and 16-bit numbers above, in either kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Either<B, W> {
    Bytes(B),
    Words(W),
}

/// A picture of either kind of sample.
pub(crate) type Image = Either<Picture<u8>, Picture<u16>>;

/// A picture of either kind to read.
pub(crate) type ImageView<'a> = Either<View<'a, u8>, View<'a, u16>>;

/// The planes of a picture of either kind, for others to read what is final of them.
pub(crate) type Shared = Either<[Arc<Filled<u8>>; 3], [Arc<Filled<u16>>; 3]>;

/// `$body` with `$picture` what an [`Either`] is, whichever its samples.
macro_rules! of_either {
    ($image:expr, $picture:ident => $body:expr) => {
        match $image {
            $crate::picture::Either::Bytes($picture) => $body,
            $crate::picture::Either::Words($picture) => $body,
        }
    };
}
pub(crate) use of_either;

impl Image {
    /// Whether a picture as [`Image::pooled`] makes is within `limits`.
    pub(crate) fn fits(
        width: usize,
        height: usize,
        bit_depth: u32,
        monochrome: bool,
        limits: &Limits,
    ) -> Result<(), Error> {
        for [w, h] in held(width, height, monochrome) {
            if bit_depth == 8 {
                Plane::<u8>::fits(w, h, limits)?;
            } else {
                Plane::<u16>::fits(w, h, limits)?;
            }
        }
        Ok(())
    }

    /// [`Picture::pooled`] with the samples `bit_depth` takes.
    pub(crate) fn pooled(
        size: [usize; 2],
        bit_depth: u32,
        monochrome: bool,
        limits: &Limits,
        pools: &Pools,
    ) -> Result<Self, Error> {
        Ok(if bit_depth == 8 {
            Self::Bytes(Picture::pooled(size, 8, monochrome, limits, pools)?)
        } else {
            Self::Words(Picture::pooled(size, bit_depth, monochrome, limits, pools)?)
        })
    }

    /// Makes every sample past the first `width` by `height` luma samples mid-grey, with
    /// chroma's beside them, as those of [`Picture::of`] are.
    pub(crate) fn grey_past(&mut self, [width, height]: [usize; 2]) {
        of_either!(self, p => {
            let grey = Sample::new(1 << (p.bit_depth - 1));
            for (plane, to) in p.planes.iter_mut().enumerate() {
                let sub = usize::from(plane > 0);
                let across = to.width;
                for y in 0..to.height {
                    let first = if y < height >> sub { width >> sub } else { 0 };
                    to.row_mut(first, y, across).fill(grey);
                }
            }
        });
    }

    /// [`Picture::bands`].
    pub(crate) fn bands(&mut self, lines: usize, limits: &Limits) -> Result<Vec<Self>, Error> {
        Ok(match self {
            Self::Bytes(p) => p
                .bands(lines, limits)?
                .into_iter()
                .map(Self::Bytes)
                .collect(),
            Self::Words(p) => p
                .bands(lines, limits)?
                .into_iter()
                .map(Self::Words)
                .collect(),
        })
    }

    /// [`Picture::join`]: false for a band of the other kind of sample, too.
    pub(crate) fn join(&mut self, band: Self) -> bool {
        match (self, band) {
            (Self::Bytes(p), Self::Bytes(band)) => p.join(band),
            (Self::Words(p), Self::Words(band)) => p.join(band),
            _ => false,
        }
    }

    /// [`Picture::hand_down`].
    pub(crate) fn hand_down(&mut self, end: usize) {
        of_either!(self, p => p.hand_down(end));
    }

    /// [`Picture::shared`].
    pub(crate) fn shared(&self) -> Shared {
        match self {
            Self::Bytes(p) => Either::Bytes(p.shared()),
            Self::Words(p) => Either::Words(p.shared()),
        }
    }

    /// [`Picture::view`].
    pub(crate) fn view(&self) -> ImageView<'_> {
        match self {
            Self::Bytes(p) => Either::Bytes(p.view()),
            Self::Words(p) => Either::Words(p.view()),
        }
    }
}
