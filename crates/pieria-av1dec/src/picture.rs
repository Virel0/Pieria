//! A decoded frame: its planes, and what later frames read of it.

use pieria_core::{Error, Limits};

use crate::plane::Plane;

/// A frame's samples.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Picture {
    /// Y, U and V. Each is held out to the next 64 luma samples past the frame, as blocks
    /// reach that far; a monochrome frame's chroma planes are empty.
    pub(crate) planes: [Plane; 3],
    /// The frame's size in luma samples: `UpscaledWidth` (the width the planes hold once
    /// superres has run) and `FrameHeight`.
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
    pub(crate) monochrome: bool,
}

impl Picture {
    /// A picture of `width` by `height` luma samples, 4:2:0 or monochrome, within `limits`.
    pub(crate) fn new(
        width: usize,
        height: usize,
        bit_depth: u32,
        monochrome: bool,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let (w, h) = (width.next_multiple_of(64), height.next_multiple_of(64));
        let chroma = if monochrome { (0, 0) } else { (w / 2, h / 2) };
        let grey = 1 << (bit_depth - 1);
        Ok(Self {
            planes: [
                Plane::new(w, h, grey, limits)?,
                Plane::new(chroma.0, chroma.1, grey, limits)?,
                Plane::new(chroma.0, chroma.1, grey, limits)?,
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
            limits.allocation(plane.data.len() as u64 * 2, 0)?;
        }
        Ok(self.clone())
    }
}
