//! A plane of samples, with room past the frame's edge for the blocks that cross it.

/// Samples of one plane, `stride` to a row; every sample is at most 16 bits.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plane {
    samples: Vec<u16>,
    stride: usize,
}

impl Plane {
    /// A plane of `width` × `rows` samples set to `fill`.
    pub(crate) fn new(width: usize, rows: usize, fill: u16) -> Self {
        Self {
            samples: vec![fill; width * rows],
            stride: width,
        }
    }

    /// The sample at column `x`, row `y`, or 0 outside the plane.
    pub(crate) fn at(&self, x: usize, y: usize) -> i32 {
        if x >= self.stride {
            return 0;
        }
        i32::from(self.samples.get(y * self.stride + x).copied().unwrap_or(0))
    }

    /// Row `y`, from column `x`, `len` samples or as many as there are.
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        let start = (y * self.stride + x).min(self.samples.len());
        let end = (start + len.min(self.stride.saturating_sub(x))).min(self.samples.len());
        self.samples.get(start..end).unwrap_or(&[])
    }

    /// Sets the sample at column `x`, row `y` to `value`; nothing outside the plane.
    pub(crate) fn set(&mut self, x: usize, y: usize, value: u16) {
        if x < self.stride
            && let Some(s) = self.samples.get_mut(y * self.stride + x)
        {
            *s = value;
        }
    }

    /// Row `y` from column `x` for writing, `len` samples or as many as there are.
    pub(crate) fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        let start = (y * self.stride + x).min(self.samples.len());
        let end = (start + len.min(self.stride.saturating_sub(x))).min(self.samples.len());
        self.samples.get_mut(start..end).unwrap_or(&mut [])
    }
}
