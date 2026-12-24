//! A decoded frame: its planes, and what later frames read of it.

use pieria_core::{Error, Limits};

use crate::plane::{Plane, Sample};

/// A frame's samples, held as `T`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Picture<T = u16> {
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

impl<T: Sample> Picture<T> {
    /// A picture of `width` by `height` luma samples, 4:2:0 or monochrome, within `limits`.
    pub(crate) fn of(
        width: usize,
        height: usize,
        bit_depth: u32,
        monochrome: bool,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let (w, h) = (width.next_multiple_of(64), height.next_multiple_of(64));
        let chroma = if monochrome { (0, 0) } else { (w / 2, h / 2) };
        let grey = T::new(1 << (bit_depth - 1));
        Ok(Self {
            planes: [
                Plane::of(w, h, grey, limits)?,
                Plane::of(chroma.0, chroma.1, grey, limits)?,
                Plane::of(chroma.0, chroma.1, grey, limits)?,
            ],
            width,
            height,
            bit_depth,
            monochrome,
        })
    }

    /// A copy of the picture, counted against `limits` as a new one is.
    pub(crate) fn clone_within(&self, limits: &Limits) -> Result<Self, Error> {
        for plane in &self.planes {
            limits.allocation((plane.data.len() * size_of::<T>()) as u64, 0)?;
        }
        Ok(self.clone())
    }
}

/// A picture of either kind of sample: bytes at 8 bits, 16-bit numbers above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Image {
    Bytes(Picture<u8>),
    Words(Picture<u16>),
}

/// `$body` with `$picture` the [`Picture`] an [`Image`] is, whichever its samples.
macro_rules! of_either {
    ($image:expr, $picture:ident => $body:expr) => {
        match $image {
            $crate::picture::Image::Bytes($picture) => $body,
            $crate::picture::Image::Words($picture) => $body,
        }
    };
}
pub(crate) use of_either;

impl Image {
    /// [`Picture::of`] with the samples `bit_depth` takes.
    pub(crate) fn new(
        width: usize,
        height: usize,
        bit_depth: u32,
        monochrome: bool,
        limits: &Limits,
    ) -> Result<Self, Error> {
        Ok(if bit_depth == 8 {
            Self::Bytes(Picture::of(width, height, 8, monochrome, limits)?)
        } else {
            Self::Words(Picture::of(width, height, bit_depth, monochrome, limits)?)
        })
    }

    /// [`Picture::clone_within`].
    pub(crate) fn clone_within(&self, limits: &Limits) -> Result<Self, Error> {
        Ok(match self {
            Self::Bytes(p) => Self::Bytes(p.clone_within(limits)?),
            Self::Words(p) => Self::Words(p.clone_within(limits)?),
        })
    }

    /// The bit depth, and whether there is no chroma.
    pub(crate) fn format(&self) -> (u32, bool) {
        of_either!(self, p => (p.bit_depth, p.monochrome))
    }
}
