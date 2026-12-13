//! Each track's display matrix, from its track header (`tkhd`), as Apple's QuickTime File Format
//! lays the header out ("Track header atoms") and describes the matrix ("Matrices"): how the
//! decoded picture is turned, flipped or scaled to be shown, such as a phone's recording made
//! upright.

use pieria_core::{Error, Limits, Source};

use crate::atom::{Reader, children, read_body};
use crate::movie::top_level;
use crate::track::long_times;

/// A track's display matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Matrix {
    /// The track's ID.
    pub track: u32,
    /// The matrix's nine values in the order stored, row by row: `a b u`, `c d v`, `x y w`. All
    /// but `u`, `v` and `w` are 16.16 fixed point; those three are 2.30. A picture is shown as
    /// stored where `a` and `d` are 1.0 and `b` and `c` are 0.
    pub values: [i32; 9],
}

impl Matrix {
    /// The rotation the matrix makes, in degrees: 0, 90, 180 or -90, as ffmpeg, observed as a
    /// black box, reads them from a track header (`docs/observations/mp4-to-matroska.md`).
    /// None for a matrix that does more than turn the picture by a quarter turn or two,
    /// such as a mirror image or a scaling; where it moves the picture (`x`, `y`) is left
    /// aside, as a single track has nothing to be placed against.
    pub fn rotation(&self) -> Option<i32> {
        const ONE: i32 = 0x1_0000;
        const MINUS_ONE: i32 = -ONE;
        let [a, b, u, c, d, v, _, _, w] = self.values;
        if (u, v, w) != (0, 0, 0x4000_0000) {
            return None;
        }
        match (a, b, c, d) {
            (ONE, 0, 0, ONE) => Some(0),
            (0, MINUS_ONE, ONE, 0) => Some(90),
            (MINUS_ONE, 0, 0, MINUS_ONE) => Some(180),
            (0, ONE, MINUS_ONE, 0) => Some(-90),
            _ => None,
        }
    }
}

/// Every track's display matrix in the MP4 or QuickTime file in `source`, in the order the
/// movie atom lists them, within `limits`. A track whose header can't be read is left out;
/// [`read`](crate::read) refuses such a file.
pub fn matrices<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Vec<Matrix>, Error> {
    let (_, moov) = top_level(source, limits)?;
    let moov = moov.ok_or(Error::Invalid {
        at: 0,
        what: "no movie atom",
    })?;
    let body = read_body(source, &moov, limits)?;
    let mut out = Vec::new();
    for trak in children(&body, moov.data_at) {
        let trak = trak?;
        if &trak.kind != b"trak" {
            continue;
        }
        let count = u64::try_from(out.len()).unwrap_or(u64::MAX);
        limits.elements(count.saturating_add(1), trak.at)?;
        // The last header, as `read` keeps it.
        let header = children(trak.body, trak.at)
            .filter_map(Result::ok)
            .filter(|c| &c.kind == b"tkhd")
            .last();
        if let Some(m) = header.and_then(|h| matrix(h.body, h.at).ok()) {
            out.push(m);
        }
    }
    Ok(out)
}

/// The track ID and matrix in a track header's `body`.
fn matrix(body: &[u8], at: u64) -> Result<Matrix, Error> {
    let mut r = Reader::new(body, at);
    let (version, _) = r.version_and_flags()?;
    let long = long_times(version, at)?;
    r.skip(if long { 16 } else { 8 })?; // creation and modification times
    let track = r.u32()?;
    r.skip(4)?; // reserved
    r.skip(if long { 8 } else { 4 })?; // duration
    r.skip(8 + 2 + 2 + 2 + 2)?; // reserved, layer, alternate group, volume, reserved
    let mut values = [0; 9];
    for v in &mut values {
        *v = r.i32()?;
    }
    Ok(Matrix { track, values })
}

#[cfg(test)]
mod tests;
