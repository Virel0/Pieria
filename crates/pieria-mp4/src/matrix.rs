//! Each track's display matrix, from its track header (`tkhd`), as Apple's QuickTime File Format
//! lays the header out ("Track header atoms") and describes the matrix ("Matrices"): how the
//! decoded picture is turned, flipped or scaled to be shown, such as a phone's recording made
//! upright.

use pieria_core::{Error, Limits, Source};

use crate::atom::{Header, Reader, children, read_body, read_header};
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

    /// How the matrix shows the picture, as ffprobe, observed as a black box, reports a display
    /// matrix (`docs/observations/display-matrix.md`): the nearest turn and whether it's a
    /// mirror image, whatever else the matrix does. None for the identity.
    pub fn orientation(&self) -> Option<Orientation> {
        if self.values == IDENTITY {
            return None;
        }
        let [a, b, _, c, d, _, _, _, _] = self.values.map(f64::from);
        let (across, down) = (a.hypot(c), b.hypot(d));
        let rotation = if across > 0.0 && down > 0.0 {
            // Within -180 to 180, so nothing is lost but the fraction.
            -(b / down).atan2(a / across).to_degrees() as i32
        } else {
            0
        };
        Some(Orientation {
            rotation,
            mirrored: a * d < b * c,
        })
    }

    /// As [`Matrix::orientation`], but None for a matrix that does more than turn the picture by
    /// quarters or mirror it, as [`Matrix::rotation`]; the identity turns it by 0.
    pub fn quarter_turn(&self) -> Option<Orientation> {
        let turn = |values, mirrored| {
            let rotation = Self { values, ..*self }.rotation()?;
            Some(Orientation { rotation, mirrored })
        };
        let [a, b, u, c, d, v, x, y, w] = self.values;
        let flipped = [a, b, u, c.checked_neg()?, d.checked_neg()?, v, x, y, w];
        turn(self.values, false).or_else(|| turn(flipped, true))
    }

    /// This matrix followed by `next`'s, as a movie's matrix applies to what its tracks show.
    fn then(&self, next: &[i32; 9]) -> [i32; 9] {
        let [a, b, u, c, d, v, x, y, w] = self.values;
        let [e, f, _, g, h, _, p, q, _] = *next;
        let sum = |one: (i32, i32), two: (i32, i32), more: i32| {
            let product = |(m, n)| i64::from(m) * i64::from(n);
            let whole = (i128::from(product(one)) + i128::from(product(two))) >> 16;
            i32::try_from(whole + i128::from(more)).unwrap_or(if whole < 0 {
                i32::MIN
            } else {
                i32::MAX
            })
        };
        [
            sum((a, e), (b, g), 0),
            sum((a, f), (b, h), 0),
            u,
            sum((c, e), (d, g), 0),
            sum((c, f), (d, h), 0),
            v,
            sum((x, e), (y, g), p),
            sum((x, f), (y, h), q),
            w,
        ]
    }
}

/// The matrix that shows a picture as it's stored.
const IDENTITY: [i32; 9] = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000];

/// How a picture is turned to be shown: where `mirrored`, first flipped top to bottom, then
/// turned counterclockwise by `rotation` degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Orientation {
    /// Degrees counterclockwise from -180 to 180, the fraction left out. Half a turn is -180
    /// where a file says no more than that.
    pub rotation: i32,
    /// Whether the picture is shown as a mirror image.
    pub mirrored: bool,
}

/// The values of a matrix that shows a picture as [`Orientation`] says, turned by `degrees`.
pub fn turning(degrees: f64, mirrored: bool) -> [i32; 9] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let fixed = |v: f64| (v * 65_536.0).round() as i32;
    let down = if mirrored { -1.0 } else { 1.0 };
    let (a, b, c, d) = (
        fixed(cos),
        fixed(-sin),
        fixed(down * sin),
        fixed(down * cos),
    );
    [a, b, 0, c, d, 0, 0, 0, 0x4000_0000]
}

/// The matrix each track's pictures are shown with, in the movie's order, within `limits`: the
/// track's own followed by the movie header's. A track whose header can't be read is left out.
/// Only the headers of the movie's and tracks' atoms are read, and these two atoms.
pub fn displayed<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Vec<Matrix>, Error> {
    let (_, Some(moov)) = top_level(source, limits)? else {
        return Ok(Vec::new());
    };
    let mut movie = IDENTITY;
    let mut tracks: Vec<Matrix> = Vec::new();
    let mut steps = 0;
    each_child(source, &moov, (limits, &mut steps), |atom, steps| {
        match &atom.kind {
            b"mvhd" => {
                let body = read_body(source, atom, limits)?;
                movie = movie_matrix(&body, atom.data_at).unwrap_or(IDENTITY);
            }
            b"trak" => {
                let mut found = None;
                each_child(source, atom, (limits, steps), |atom, _| {
                    if &atom.kind == b"tkhd" {
                        let body = read_body(source, atom, limits)?;
                        found = matrix(&body, atom.data_at).ok();
                    }
                    Ok(())
                })?;
                tracks.extend(found);
            }
            _ => {}
        }
        Ok(())
    })?;
    for track in &mut tracks {
        track.values = track.then(&movie);
    }
    Ok(tracks)
}

/// Calls `each` with the header of every atom in `parent`, up to one that runs past it, counting
/// them in `steps` against `limits`.
fn each_child<S: Source + ?Sized>(
    source: &S,
    parent: &Header,
    (limits, steps): (&Limits, &mut u64),
    mut each: impl FnMut(&Header, &mut u64) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut at = parent.data_at;
    let end = parent.end.or(source.size()).unwrap_or(at);
    while at.saturating_add(8) <= end {
        *steps = steps.saturating_add(1);
        limits.elements(*steps, at)?;
        let atom = match read_header(source, at) {
            Ok(atom) => atom,
            Err(e @ Error::Read { .. }) => return Err(e),
            Err(_) => break,
        };
        let Some(next) = atom.end.filter(|&next| next <= end) else {
            break;
        };
        each(&atom, steps)?;
        at = next;
    }
    Ok(())
}

/// The matrix in a movie header's `body`.
fn movie_matrix(body: &[u8], at: u64) -> Result<[i32; 9], Error> {
    let mut r = Reader::new(body, at);
    let (version, _) = r.version_and_flags()?;
    let long = long_times(version, at)?;
    // Creation and modification times, time scale and duration, then rate, volume and reserved.
    r.skip(if long { 28 } else { 16 } + 4 + 2 + 10)?;
    values(&mut r)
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
    let values = values(&mut r)?;
    Ok(Matrix { track, values })
}

/// A matrix's nine values.
fn values(r: &mut Reader<'_>) -> Result<[i32; 9], Error> {
    let mut values = [0; 9];
    for v in &mut values {
        *v = r.i32()?;
    }
    Ok(values)
}

#[cfg(test)]
mod tests;
