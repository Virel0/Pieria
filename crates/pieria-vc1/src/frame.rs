//! Pictures in memory: a frame's three planes, each of whole macroblocks, and where a
//! picture's samples lie in them (a frame's every line, or one field's).

use pieria_core::{Error, Limits};

/// A frame's planes: luma, then the two colour difference planes at half its size. Each
/// holds whole macroblocks, `stride` samples a line.
#[derive(Debug, Default)]
pub(crate) struct Frame {
    pub(crate) data: [Vec<u8>; 3],
    pub(crate) stride: [usize; 3],
    pub(crate) lines: [usize; 3],
    /// Whether the frame was coded interlaced, as a frame or as two fields: predictions
    /// reaching past its top or bottom then repeat lines by field (clause 8.3.2).
    pub(crate) interlaced: bool,
}

impl Clone for Frame {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
            ..*self
        }
    }

    /// Copies `source` into the memory the frame has.
    fn clone_from(&mut self, source: &Self) {
        self.data.clone_from(&source.data);
        (self.stride, self.lines) = (source.stride, source.lines);
        self.interlaced = source.interlaced;
    }
}

impl Frame {
    /// A frame of `mb_w` by `mb_h` macroblocks, within `limits`.
    pub(crate) fn new(mb_w: usize, mb_h: usize, limits: &Limits) -> Result<Self, Error> {
        let mut f = Self {
            stride: [mb_w * 16, mb_w * 8, mb_w * 8],
            lines: [mb_h * 16, mb_h * 8, mb_h * 8],
            ..Self::default()
        };
        let sizes = f.stride.iter().zip(&f.lines);
        for (plane, (data, (&stride, &lines))) in f.data.iter_mut().zip(sizes).enumerate() {
            let bytes = limits.allocation((stride as u64).saturating_mul(lines as u64), 0)?;
            // Colour difference samples are mid-grey until written.
            *data = vec![if plane == 0 { 0 } else { 128 }; bytes];
        }
        Ok(f)
    }

    /// Whether the frame is of `mb_w` by `mb_h` macroblocks.
    pub(crate) fn fits(&self, mb_w: usize, mb_h: usize) -> bool {
        self.stride[0] == mb_w * 16 && self.lines[0] == mb_h * 16
    }

    /// Plane `plane`'s samples and stride.
    #[inline]
    pub(crate) fn plane(&self, plane: usize) -> (&[u8], usize) {
        (
            self.data.get(plane).map(Vec::as_slice).unwrap_or_default(),
            self.stride.get(plane).copied().unwrap_or(1),
        )
    }

    /// Plane `plane`'s samples to write, and its stride.
    #[inline]
    pub(crate) fn plane_mut(&mut self, plane: usize) -> (&mut [u8], usize) {
        (
            self.data
                .get_mut(plane)
                .map(Vec::as_mut_slice)
                .unwrap_or_default(),
            self.stride.get(plane).copied().unwrap_or(1),
        )
    }
}

/// Which of a frame's lines a picture covers: all of them, or those of one field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lines {
    /// The frame line of the picture's first line: 0, or 1 for a bottom field.
    pub(crate) first: usize,
    /// Frame lines from one picture line to the next: 1, or 2 for a field.
    pub(crate) step: usize,
}

impl Lines {
    /// Every line of the frame.
    pub(crate) const FRAME: Self = Self { first: 0, step: 1 };

    /// The lines of the top field, or of the bottom one.
    pub(crate) fn field(bottom: bool) -> Self {
        Self {
            first: usize::from(bottom),
            step: 2,
        }
    }

    /// Where the picture's line `y` starts in a plane of `stride`.
    #[inline(always)]
    pub(crate) fn at(self, y: usize, stride: usize) -> usize {
        (self.first + y * self.step) * stride
    }
}

/// Writes the `w` by `h` samples of `block` (eight to a row) plus `bias`, clamped to 8 bits,
/// at `start` of `plane`, lines `pitch` apart.
#[inline]
pub(crate) fn put_block(
    plane: &mut [u8],
    start: usize,
    pitch: usize,
    block: &[i16; 64],
    bias: i16,
) {
    for (y, row) in block.as_chunks::<8>().0.iter().enumerate() {
        let Some(out) = plane.get_mut(start + y * pitch..start + y * pitch + 8) else {
            return;
        };
        for (o, &v) in out.iter_mut().zip(row) {
            *o = v.saturating_add(bias).clamp(0, 255) as u8;
        }
    }
}

/// Adds the residual `block` to the samples at `start` of `plane`, clamped to 8 bits.
#[inline]
pub(crate) fn add_block(plane: &mut [u8], start: usize, pitch: usize, block: &[i16; 64]) {
    for (y, row) in block.as_chunks::<8>().0.iter().enumerate() {
        let Some(out) = plane.get_mut(start + y * pitch..start + y * pitch + 8) else {
            return;
        };
        for (o, &v) in out.iter_mut().zip(row) {
            *o = i16::from(*o).saturating_add(v).clamp(0, 255) as u8;
        }
    }
}
