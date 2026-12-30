//! Turning pictures upright: by quarter turns, and as mirror images, as a file's display matrix
//! asks (`docs/decisions/picture-turning.md`). Samples are only moved, none is changed.

/// Samples across and down each piece of a picture turned at a time, so that a turn by a quarter
/// reads and writes a few cache lines over and over rather than one a sample.
const TILE: usize = 16;

/// A turn by quarters, and whether the picture is mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn {
    /// Whether rows become columns.
    quarter: bool,
    /// Whether the picture given is read from right to left.
    leftwards: bool,
    /// Whether it's read from the bottom up.
    upwards: bool,
}

impl Turn {
    /// The turn that flips a picture top to bottom where it's `mirrored`, then turns it
    /// counterclockwise by `rotation` degrees, which come with their fraction left out: 89 is taken
    /// as 90, and 179 as 180. None for an angle that isn't a number of quarter turns.
    pub fn new(rotation: i32, mirrored: bool) -> Option<Self> {
        let rotation = match rotation % 90 {
            0 => rotation,
            89 => rotation.checked_add(1)?,
            -89 => rotation.checked_sub(1)?,
            _ => return None,
        };
        // Counterclockwise by a quarter, the last column comes out as the first row.
        let (quarter, leftwards, upwards) = match rotation.rem_euclid(360) {
            0 => (false, false, false),
            90 => (true, true, false),
            180 => (false, true, true),
            _ => (true, false, true),
        };
        Some(Self {
            quarter,
            leftwards,
            upwards: upwards != mirrored,
        })
    }

    /// Whether it changes a picture at all.
    pub fn changes(self) -> bool {
        self.quarter || self.leftwards || self.upwards
    }

    /// Whether width and height change places.
    pub fn swaps(self) -> bool {
        self.quarter
    }

    /// A width and height, or anything else that goes with them, once turned; or of a turned
    /// picture, before.
    pub fn sides<T>(self, [across, down]: [T; 2]) -> [T; 2] {
        if self.quarter {
            [down, across]
        } else {
            [across, down]
        }
    }

    /// The turn that undoes this one.
    pub fn back(self) -> Self {
        let (leftwards, upwards) = if self.quarter {
            (self.upwards, self.leftwards)
        } else {
            (self.leftwards, self.upwards)
        };
        Self {
            leftwards,
            upwards,
            ..self
        }
    }

    /// Where the left and top edge of a `size` rectangle at `at` come, in a picture of `within`,
    /// once it's turned.
    pub fn place(self, at: [i32; 2], size: [u32; 2], within: [u32; 2]) -> [i32; 2] {
        let from_the_end = |at: i32, size: u32, within: u32| {
            let far = i64::from(within) - i64::from(at) - i64::from(size);
            i32::try_from(far).unwrap_or(if far < 0 { i32::MIN } else { i32::MAX })
        };
        let ([x, y], [w, h], [width, height]) = (at, size, within);
        self.sides([
            if self.leftwards {
                from_the_end(x, w, width)
            } else {
                x
            },
            if self.upwards {
                from_the_end(y, h, height)
            } else {
                y
            },
        ])
    }

    /// Turns a plane of `width` by `height` samples of `N` bytes, a line every `stride` samples in
    /// `from`, into `to`, whose lines follow each other. A plane shorter than that is turned as far
    /// as it goes.
    pub fn plane<const N: usize>(
        self,
        (from, stride): (&[u8], usize),
        [width, height]: [usize; 2],
        to: &mut [u8],
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let (from, to) = (from.as_chunks::<N>().0, to.as_chunks_mut::<N>().0);
        let line = |y: usize| {
            let y = if self.upwards {
                (height - 1).saturating_sub(y)
            } else {
                y
            };
            let start = y.saturating_mul(stride);
            from.get(start..start.saturating_add(width))
                .unwrap_or_default()
        };
        if self.quarter {
            self.quarter_turned(&line, [width, height], to);
            return;
        }
        for (y, to) in to.chunks_exact_mut(width).take(height).enumerate() {
            let line = line(y);
            if self.leftwards {
                to.iter_mut()
                    .zip(line.iter().rev())
                    .for_each(|(t, f)| *t = *f);
            } else {
                to.iter_mut().zip(line).for_each(|(t, f)| *t = *f);
            }
        }
    }

    /// Turns a plane whose rows become columns, a tile at a time: `line` gives each column of `to`,
    /// from left to right.
    fn quarter_turned<'a, const N: usize>(
        self,
        line: &impl Fn(usize) -> &'a [[u8; N]],
        [width, height]: [usize; 2],
        to: &mut [[u8; N]],
    ) {
        let lines = to.chunks_exact_mut(height).take(width);
        let mut bands: Vec<&mut [[u8; N]]> = lines.collect();
        for (n, band) in bands.chunks_mut(TILE).enumerate() {
            // The band's lines are these columns of the picture given.
            let first = if self.leftwards {
                width.saturating_sub(n * TILE + band.len())
            } else {
                n * TILE
            };
            if self.leftwards {
                band.reverse();
            }
            for x in (0..height).step_by(TILE) {
                let mut tile = [[[0; N]; TILE]; TILE];
                for (k, row) in tile.iter_mut().enumerate().take(height - x) {
                    let from = line(x + k).get(first..).unwrap_or_default();
                    match from.first_chunk::<TILE>() {
                        Some(whole) => *row = *whole,
                        None => row.iter_mut().zip(from).for_each(|(t, f)| *t = *f),
                    }
                }
                let turned = transposed(&tile);
                for (to, row) in band.iter_mut().zip(&turned) {
                    let to = to.get_mut(x..).unwrap_or_default();
                    match to.first_chunk_mut::<TILE>() {
                        Some(whole) => *whole = *row,
                        None => to.iter_mut().zip(row).for_each(|(t, f)| *t = *f),
                    }
                }
            }
        }
    }
}

/// A tile with its rows as columns.
#[inline]
fn transposed<const N: usize>(tile: &[[[u8; N]; TILE]; TILE]) -> [[[u8; N]; TILE]; TILE] {
    let mut out = [[[0; N]; TILE]; TILE];
    for (x, row) in out.iter_mut().enumerate() {
        for (to, from) in row.iter_mut().zip(tile) {
            if let Some(sample) = from.get(x) {
                *to = *sample;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
