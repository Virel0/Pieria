//! Making whole pictures of interlaced ones on the processor, for 4:2:0 video of 8 and 10 bits
//! (`docs/decisions/deinterlacing.md`).
//!
//! An interlaced picture holds two fields, each of every other line, taken one after the other. A
//! [`Deinterlacer`] keeps the lines of the field shown first and makes the other half of the
//! picture as it was at that moment, so there is one picture out for each one in. It looks at the
//! picture itself and one near it, the one before as a rule:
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
mod lying;
mod making;
mod plain;
mod repeats;
mod share;
#[allow(unsafe_code)]
mod simd;
mod standing;
#[cfg(feature = "twins")]
#[doc(hidden)]
pub mod twins;
mod weights;

use pieria_core::{Error, Limits, Threads};

use film::Belongs;
pub use lying::{Fields, Lying};
use lying::{Mirrored, Planes};
use making::{Hand, Job, Work};
pub use making::{Maker, Making};
use plain::Tally;
use simd::{Level, Lines};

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
    /// What the last picture was of, unless the next one starts anew.
    of: Option<(Shape, First)>,
    /// How many threads share a picture where nothing else says.
    threads: Threads,
    /// What each thread writes to on the way.
    hands: Vec<Hand>,
    tallies: Vec<Tally>,
}

/// What is said of a picture of another size than its shape.
const SIZE: &str = "a picture to deinterlace isn't of the size it's said to be";

impl Deinterlacer {
    /// One for pictures that `limits` allow.
    pub fn new(limits: &Limits) -> Self {
        Self::threaded(Threads::ONE, limits)
    }

    /// The same, sharing each picture among `threads`, or among fewer where it's small. Every count
    /// makes the same pictures.
    pub fn threaded(threads: Threads, limits: &Limits) -> Self {
        Self::at(simd::level(), threads, limits)
    }

    fn at(level: Level, threads: Threads, limits: &Limits) -> Self {
        Self {
            level,
            limits: *limits,
            of: None,
            threads,
            hands: Vec::new(),
            tallies: Vec::new(),
        }
    }

    /// Has the next picture be made as by a new deinterlacer, which hasn't seen those so far.
    pub fn restart(&mut self) {
        self.of = None;
    }

    /// Puts the interlaced picture `now` of `shape` in `out` as a whole one, of the moment of its
    /// field `first`. What stands still is told by the pictures given before this one too, back to the
    /// last [`Deinterlacer::restart`], picture not given the one before it, or change of shape or field. Gives false, `out` left as it was, where `now` is whole as it is.
    pub fn picture(
        &mut self,
        shape: Shape,
        now: (&[u8], First),
        near: Near<&[u8]>,
        out: &mut Vec<u8>,
    ) -> Result<bool, Error> {
        self.packed(shape, now, (near, false), out)
    }

    /// The same for a picture that only repeats the last one made, from the one `before` both: as that one
    /// was made, since a repeat says nothing of what stands still.
    pub fn again(
        &mut self,
        shape: Shape,
        now: (&[u8], First),
        before: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<bool, Error> {
        self.packed(shape, now, (Near::Before(before), true), out)
    }

    fn packed(
        &mut self,
        shape: Shape,
        (now, first): (&[u8], First),
        (near, repeats): (Near<&[u8]>, bool),
        out: &mut Vec<u8>,
    ) -> Result<bool, Error> {
        let bytes = self.limits.allocation(shape.bytes(), 0)?;
        if now.len() != bytes || near.get().is_some_and(|near| near.len() != bytes) {
            return Err(Error::Invalid { at: 0, what: SIZE });
        }
        match shape.depth {
            8 => {
                let planes = |samples| Planes::packed(shape, samples);
                let pictures = (planes(now), near.map(planes));
                let Some(job) = self.begin(shape, first, pictures, repeats) else {
                    return Ok(false);
                };
                out.resize(bytes, 0);
                job.samples(false, out)?;
            }
            10 => {
                let planes = |bytes| Planes::packed(shape, <[u8]>::as_chunks::<2>(bytes).0);
                let pictures = (planes(now), near.map(planes));
                let Some(job) = self.begin(shape, first, pictures, repeats) else {
                    return Ok(false);
                };
                out.resize(bytes, 0);
                job.samples(false, out.as_chunks_mut::<2>().0)?;
            }
            _ => {
                return Err(Error::Unsupported {
                    at: 0,
                    what: "deinterlacing at other than 8 or 10 bits",
                });
            }
        }
        Ok(true)
    }

    /// What makes the interlaced picture `now`, read where it lies, whole, of the moment of its field
    /// `first`, as [`Deinterlacer::picture`] does, or [`Deinterlacer::again`] where it only `repeats` the
    /// one before it: all at once or a line at a time. None where it is whole as it is.
    pub fn lying<'p>(
        &mut self,
        (now, first): (&Lying<'p>, First),
        near: Near<&Lying<'p>>,
        repeats: bool,
    ) -> Result<Option<Making<'_, 'p>>, Error> {
        let shape = Shape {
            size: now.size,
            depth: 8,
        };
        self.limits.allocation(shape.bytes(), 0)?;
        let planes = |picture: &Lying<'p>| {
            let planes = Planes::lying(picture).filter(|_| picture.size == shape.size);
            planes.ok_or(Error::Invalid { at: 0, what: SIZE })
        };
        let near = match near {
            Near::Before(near) => Near::Before(planes(near)?),
            Near::After(near) => Near::After(planes(near)?),
            Near::Alone => Near::Alone,
        };
        let job = self.begin(shape, first, (planes(now)?, near), repeats);
        Ok(job.map(Making))
    }

    /// Settles what the picture `now` needs; none where it is whole.
    fn begin<'p, S: Lines>(
        &mut self,
        shape: Shape,
        first: First,
        (now, near): (Planes<'p, S>, Near<Planes<'p, S>>),
        repeats: bool,
    ) -> Option<Job<'_, 'p, S>> {
        let goes_on = matches!(near, Near::Before(_)) && self.of == Some((shape, first));
        self.of = Some((shape, first));
        if !goes_on {
            self.hands.iter_mut().for_each(Hand::restart);
        }
        let missing = match first {
            First::Top => 1,
            First::Bottom => 0,
        };
        let [luma, cb, cr] = now.each;
        let [of_luma, of_cb, of_cr] = [0, 1, 2].map(|n| near.map(|near| near.plane(n)));
        let belongs = if luma.high < 2 {
            Belongs::After
        } else {
            film::belongs(self.level, (luma, of_luma), missing, &mut self.tallies)
        };
        let work = Work {
            level: self.level,
            planes: [(luma, of_luma), (cb, of_cb), (cr, of_cr)],
            pairs: now.pairs,
            missing,
            belongs,
            counts: !repeats,
        };
        (belongs != Belongs::After).then(|| Job::new(work, self.threads, &mut self.hands))
    }

    /// Whether the pictures `a` and `b` of `shape` show the same but for what coding them left, and, given
    /// `other`, are much nearer to each other than `b` is to that: then one of them only repeats the
    /// other, whose two fields may well differ.
    pub fn alike(
        &self,
        shape: Shape,
        [a, b]: [&[u8]; 2],
        other: Option<&[u8]>,
    ) -> Result<bool, Error> {
        let bytes = self.limits.allocation(shape.bytes(), 0)?;
        if [Some(a), Some(b), other]
            .iter()
            .flatten()
            .any(|p| p.len() != bytes)
        {
            return Err(Error::Invalid { at: 0, what: SIZE });
        }
        Ok(match shape.depth {
            8 => {
                let luma = |picture| Planes::packed(shape, picture).plane(0);
                self.repeats([a, b].map(luma), other.map(luma))
            }
            _ => {
                let luma =
                    |picture| Planes::packed(shape, <[u8]>::as_chunks::<2>(picture).0).plane(0);
                self.repeats([a, b].map(luma), other.map(luma))
            }
        })
    }

    /// [`Deinterlacer::alike`] of pictures read where they lie.
    pub fn alike_lying(
        &self,
        [a, b]: [&Lying<'_>; 2],
        other: Option<&Lying<'_>>,
    ) -> Result<bool, Error> {
        let luma = |picture| luma_of(picture, a.size);
        Ok(self.repeats([luma(a)?, luma(b)?], other.map(luma).transpose()?))
    }

    /// [`Deinterlacer::alike`] of their luma.
    fn repeats<S: Lines>(
        &self,
        [a, b]: [Mirrored<'_, S>; 2],
        other: Option<Mirrored<'_, S>>,
    ) -> bool {
        let apart = repeats::apart(self.level, [a, b], repeats::ALIKE);
        if apart > repeats::ALIKE {
            return false;
        }
        let least = apart * repeats::NEARER;
        other.is_none_or(|other| repeats::apart(self.level, [b, other], least) > least)
    }
}

/// The luma of `picture`, if that is one of `size`.
fn luma_of<'p>(picture: &Lying<'p>, size: [u32; 2]) -> Result<Mirrored<'p, u8>, Error> {
    let planes = Planes::lying(picture).filter(|_| picture.size == size);
    planes
        .map(|planes| planes.plane(0))
        .ok_or(Error::Invalid { at: 0, what: SIZE })
}

impl Shape {
    /// The bytes a picture takes.
    fn bytes(self) -> u64 {
        let [w, h] = self.size.map(u64::from);
        let samples = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
        samples.saturating_mul(if self.depth > 8 { 2 } else { 1 })
    }
}

#[cfg(test)]
mod tests;
