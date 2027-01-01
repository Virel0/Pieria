//! The picture a flow codes, read in place: each job copies the part it works on, so the
//! picture is never copied whole.

use pieria_core::Error;

use crate::frame::{SB4, TileRect};
use crate::lean::Rows;
use crate::plane::Plane;

/// A picture whose planes aren't what the settings say, or hold samples past the bit depth.
pub(crate) const INVALID: Error = Error::Invalid {
    at: 0,
    what: "AV1 encoder picture planes",
};

/// A picture's planes, checked to be of their sizes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a, S = u16> {
    /// The samples of each plane, by rows, and how far apart rows start.
    pub(crate) planes: [Rows<'a, S>; 3],
    /// Each plane's width and height.
    pub(crate) sizes: [(usize, usize); 3],
    /// The largest sample the bit depth has.
    pub(crate) max: u16,
}

impl<S: Copy + Into<u16>> Source<'_, S> {
    /// The `w` × `h` samples of `plane` at column `x` of row `y`, inside it: past its right
    /// and bottom edges, its last column and row again.
    fn window(&self, plane: usize, (x, y): (usize, usize), (w, h): (usize, usize)) -> Plane {
        let (Some(&(samples, stride)), Some(&(pw, ph))) =
            (self.planes.get(plane), self.sizes.get(plane))
        else {
            return Plane::window(x, y, w, h);
        };
        Plane::gathered((x, y), (w, h), |row, out| {
            let start = row.min(ph.saturating_sub(1)) * stride;
            let line = samples.get(start + x..start + pw).unwrap_or(&[]);
            let inside = line.get(..line.len().min(w)).unwrap_or(&[]);
            out.extend(inside.iter().map(|&s| s.into()));
            let last = line.last().map_or(0, |&s| s.into());
            out.extend(std::iter::repeat_n(last, w - inside.len()));
        })
    }

    /// The samples of the superblock at 4 × 4 block `r`, `c`.
    pub(super) fn superblock(&self, r: usize, c: usize) -> [Plane; 3] {
        std::array::from_fn(|plane| {
            let sub = plane.min(1);
            let at = ((c * 4) >> sub, (r * 4) >> sub);
            self.window(plane, at, (64 >> sub, 64 >> sub))
        })
    }

    /// The luma samples of the superblock at 4 × 4 block `r`, `c`.
    pub(super) fn luma(&self, r: usize, c: usize) -> Plane {
        self.window(0, (c * 4, r * 4), (64, 64))
    }

    /// The samples of the superblock row at 4 × 4 block row `r` of `tile`.
    pub(super) fn row(&self, tile: TileRect, r: usize) -> [Plane; 3] {
        let (from, to) = (tile.col_start * 4, tile.col_end.div_ceil(SB4) * 64);
        std::array::from_fn(|plane| {
            let sub = plane.min(1);
            let at = (from >> sub, (r * 4) >> sub);
            self.window(plane, at, ((to - from) >> sub, 64 >> sub))
        })
    }

    /// Whether no sample of `part`, a part of the picture, is past the bit depth.
    pub(super) fn holds(&self, part: &[Plane]) -> bool {
        part.iter().all(|p| p.most() <= self.max)
    }
}

#[cfg(test)]
mod tests;
