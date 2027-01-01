//! Making whole pictures of interlaced ones on the processor, for 4:2:0 video of 8 and 10 bits
//! (`docs/decisions/deinterlacing.md`).
//!
//! An interlaced picture holds two fields, each of every other line, taken one after the other. A
//! [`Deinterlacer`] keeps the lines of the field shown first and makes the other half of the
//! picture as it was at that moment, so there is one picture out for each one in. It looks at the
//! picture itself and the one before it, never further:
//!
//! - **Still places** keep the other field's lines: nothing of their detail is lost.
//! - **Moving places** are made of the lines above and below, along an edge where one runs there,
//!   the same place in the fields before and after, and the median of these, each counting as much as
//!   the amount of movement says it should (`weights`).
//! - **Film** in an interlaced stream, both of whose fields are of one moment, stays as it is, and
//!   the pictures a telecine makes of two film frames get the lines that belong to them (`film`).
//!
//! The methods are published ones; the numbers are Pieria's own.

#![deny(unsafe_code)]

mod film;
mod plain;
#[allow(unsafe_code)]
mod simd;
#[cfg(feature = "twins")]
#[doc(hidden)]
pub mod twins;
mod weights;

use pieria_core::{Error, Limits};

use film::Belongs;
use plain::Tally;
use simd::{Level, Lines};
use weights::{CHROMA, LUMA, Weights};

/// The field of an interlaced picture that was taken, and is shown, first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum First {
    /// That of the top line, and of every other one from it on.
    Top,
    /// That of the second line.
    Bottom,
}

/// How pictures lie in their bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// The width and height in luma samples.
    pub size: [u32; 2],
    /// The bits a sample has: 8 (NV12), or 10 in the high bits of 16 (P010). Chroma is half as
    /// wide and high, rounded up, and no line has anything after it.
    pub depth: u8,
}

/// The picture shown next to one, of the same shape, if it may be looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Near<T> {
    /// The one before it.
    Before(T),
    /// The one after it, for the first picture of a stream or of a part made by itself.
    After(T),
    /// None: a picture by itself.
    Alone,
}

impl<T> Near<T> {
    fn map<U>(self, f: impl FnOnce(T) -> U) -> Near<U> {
        match self {
            Self::Before(t) => Near::Before(f(t)),
            Self::After(t) => Near::After(f(t)),
            Self::Alone => Near::Alone,
        }
    }

    fn get(self) -> Option<T> {
        match self {
            Self::Before(t) | Self::After(t) => Some(t),
            Self::Alone => None,
        }
    }
}

/// Makes whole pictures of interlaced ones, one at a time.
#[derive(Debug, Clone)]
pub struct Deinterlacer {
    level: Level,
    limits: Limits,
    /// How far apart the two pictures are on the five lines around the one made.
    apart: [Vec<u8>; 5],
    /// Movement, on its way and done.
    moved: [Vec<u8>; 2],
    tallies: Vec<Tally>,
}

/// A plane whose lines go on above and below it: mirrored, so that each field's stay its own.
#[derive(Debug, Clone, Copy)]
struct Mirrored<'a, S> {
    samples: &'a [S],
    wide: usize,
    /// Two lines at least.
    high: usize,
}

impl<'a, S> Mirrored<'a, S> {
    fn line(&self, y: isize) -> &'a [S] {
        let last = self.high as isize - 1;
        let mut y = y;
        // Lines are asked for three past the edge at most, which two lines mirror twice.
        while y < 0 || y > last {
            y = if y < 0 { -y } else { 2 * last - y };
        }
        let start = y as usize * self.wide;
        self.samples.get(start..start + self.wide).unwrap_or(&[])
    }
}

impl Deinterlacer {
    /// One for pictures that `limits` allow.
    pub fn new(limits: &Limits) -> Self {
        Self::at(simd::level(), limits)
    }

    fn at(level: Level, limits: &Limits) -> Self {
        Self {
            level,
            limits: *limits,
            apart: Default::default(),
            moved: Default::default(),
            tallies: Vec::new(),
        }
    }

    /// Puts the interlaced picture `now` of `shape` in `out` as a whole one, of the moment of its
    /// field `first`. Gives false, `out` left as it was, where `now` is whole as it is.
    pub fn picture(
        &mut self,
        shape: Shape,
        (now, first): (&[u8], First),
        near: Near<&[u8]>,
        out: &mut Vec<u8>,
    ) -> Result<bool, Error> {
        let bytes = self.limits.allocation(shape.bytes(), 0)?;
        if now.len() != bytes || near.get().is_some_and(|near| near.len() != bytes) {
            return Err(Error::Invalid {
                at: 0,
                what: "a picture to deinterlace isn't of the size it's said to be",
            });
        }
        match shape.depth {
            8 => {
                let job = Job::new(shape.size, (now, first), near);
                Ok(self.whole(&job, now, |out| out, out))
            }
            10 => {
                let samples = |bytes| <[u8]>::as_chunks::<2>(bytes).0;
                let job = Job::new(shape.size, (samples(now), first), near.map(samples));
                Ok(self.whole(&job, now, |out| out.as_chunks_mut::<2>().0, out))
            }
            _ => Err(Error::Unsupported {
                at: 0,
                what: "deinterlacing at other than 8 or 10 bits",
            }),
        }
    }

    /// Does `job` into `out`, seen as samples by `samples`; `now` is the picture's bytes.
    fn whole<S: Lines>(
        &mut self,
        job: &Job<'_, S>,
        now: &[u8],
        samples: impl FnOnce(&mut [u8]) -> &mut [S],
        out: &mut Vec<u8>,
    ) -> bool {
        let missing = job.missing;
        let [luma, _] = job.planes;
        let belongs = if luma.0.high < 2 {
            Belongs::After
        } else {
            film::belongs(self.level, luma, missing, &mut self.tallies)
        };
        if belongs == Belongs::After {
            return false;
        }
        out.clear();
        out.extend_from_slice(now);
        let mut left = samples(out);
        for (plane, weights, step) in [(job.planes[0], &LUMA, 1), (job.planes[1], &CHROMA, 2)] {
            let (now, near) = plane;
            let Some((own, rest)) = left.split_at_mut_checked(now.wide * now.high) else {
                break;
            };
            left = rest;
            let lines = own.chunks_exact_mut(now.wide.max(1)).enumerate();
            let lines = lines.skip(missing).step_by(2);
            match (belongs, near) {
                // One line of chroma is of both fields.
                _ if now.high < 2 => {}
                (Belongs::Before, Near::Before(before)) => {
                    lines.for_each(|(y, line)| line.copy_from_slice(before.line(y as isize)));
                }
                _ => self.lines((now, near), (weights, step), lines),
            }
        }
        true
    }

    /// Makes `lines` of a plane, each given with its place, the one two lines on from the last.
    fn lines<'o, S: Lines + 'o>(
        &mut self,
        (now, near): (Mirrored<'_, S>, Near<Mirrored<'_, S>>),
        (weights, step): (&Weights, usize),
        lines: impl Iterator<Item = (usize, &'o mut [S])>,
    ) {
        let Self {
            level,
            apart,
            moved: [raw, moved],
            ..
        } = self;
        for room in apart.iter_mut().chain([&mut *raw]) {
            room.clear();
            room.resize(now.wide, 0);
        }
        // By itself, a picture says nothing of movement, so all of it is taken to move.
        moved.clear();
        moved.resize(now.wide, u8::MAX);
        let mut next = None;
        for (y, out) in lines {
            let y = y as isize;
            if let Some(other) = near.get() {
                // All but the last two lines around were around the line before this one too.
                let from = next.unwrap_or(y - 2);
                let new = (y + 3 - from) as usize;
                apart.rotate_left(new);
                for (room, y) in apart.iter_mut().skip(5 - new).zip(from..) {
                    S::differ(*level, now.line(y), other.line(y), room);
                }
                next = Some(y + 3);
                let apart = apart.each_ref().map(Vec::as_slice);
                simd::moved(*level, apart, step, raw, moved);
            }
            // The first picture's other field is as far from its moment as one before it would be.
            let before = match near {
                Near::Before(before) => before,
                Near::After(_) | Near::Alone => now,
            };
            let near = plain::Near {
                own: [y - 3, y - 1, y + 1, y + 3].map(|y| now.line(y)),
                before: [y - 2, y, y + 2].map(|y| before.line(y)),
                after: [y - 2, y, y + 2].map(|y| now.line(y)),
            };
            S::line(*level, &near, (moved, weights), step, out);
        }
    }
}

impl Shape {
    /// The bytes a picture takes.
    fn bytes(self) -> u64 {
        let [w, h] = self.size.map(u64::from);
        let samples = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
        samples.saturating_mul(if self.depth > 8 { 2 } else { 1 })
    }
}

/// A plane of a picture, and the same of the one near it.
type Pair<'a, S> = (Mirrored<'a, S>, Near<Mirrored<'a, S>>);

/// A picture to make whole.
struct Job<'a, S> {
    /// Luma, then Cb and Cr in turns.
    planes: [Pair<'a, S>; 2],
    /// The first line missing: 1 or 0.
    missing: usize,
}

impl<'a, S> Job<'a, S> {
    fn new(size: [u32; 2], (now, first): (&'a [S], First), near: Near<&'a [S]>) -> Self {
        let [w, h] = size.map(|side| side as usize);
        let plane = |start: usize, wide, high| {
            let of = |samples: &'a [S]| Mirrored {
                samples: samples.get(start..start + wide * high).unwrap_or(&[]),
                wide,
                high,
            };
            (of(now), near.map(of))
        };
        Self {
            planes: [
                plane(0, w, h),
                plane(w * h, 2 * w.div_ceil(2), h.div_ceil(2)),
            ],
            missing: match first {
                First::Top => 1,
                First::Bottom => 0,
            },
        }
    }
}

#[cfg(test)]
mod tests;
