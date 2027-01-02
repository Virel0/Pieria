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
use plain::Tally;
use simd::{Level, Lines};
use standing::{Held, Place, Standing};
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
    /// What the last picture was of, unless the next one starts anew.
    of: Option<(Shape, First)>,
    /// What each thread writes to on the way, as many as pictures are shared among.
    hands: Vec<Hand>,
    tallies: Vec<Tally>,
}

/// What one thread writes to on the way.
#[derive(Debug, Clone, Default)]
struct Hand {
    /// How far apart the two pictures are on the five lines around the one made.
    apart: [Vec<u8>; 5],
    /// The same of the most beside each sample.
    spread: [Vec<u8>; 5],
    /// Movement, on its way and done.
    moved: [Vec<u8>; 2],
    /// What has stood still in its share of the luma so far.
    standing: Standing,
}

/// The luma samples worth a thread: far more work than starting one.
const SHARE: usize = 1 << 19;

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
            hands: vec![Hand::default(); threads.get()],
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
        (now, first): (&[u8], First),
        near: Near<&[u8]>,
        out: &mut Vec<u8>,
    ) -> Result<bool, Error> {
        let bytes = self.limits.allocation(shape.bytes(), 0)?;
        if now.len() != bytes || near.get().is_some_and(|near| near.len() != bytes) {
            return Err(Error::Invalid { at: 0, what: SIZE });
        }
        let goes_on = matches!(near, Near::Before(_)) && self.of == Some((shape, first));
        self.of = Some((shape, first));
        if !goes_on {
            self.hands.iter_mut().for_each(|h| h.standing.restart());
        }
        match shape.depth {
            8 => {
                let job = Job::new(shape.size, (now, first), near);
                self.whole(&job, now, |out| out, out)
            }
            10 => {
                let samples = |bytes| <[u8]>::as_chunks::<2>(bytes).0;
                let job = Job::new(shape.size, (samples(now), first), near.map(samples));
                self.whole(&job, now, |out| out.as_chunks_mut::<2>().0, out)
            }
            _ => Err(Error::Unsupported {
                at: 0,
                what: "deinterlacing at other than 8 or 10 bits",
            }),
        }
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
        self.pause(true);
        let made = self.picture(shape, now, Near::Before(before), out);
        self.pause(false);
        made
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
        let apart = repeats::apart(self.level, shape, [a, b], repeats::ALIKE);
        if apart > repeats::ALIKE {
            return Ok(false);
        }
        let least = apart * repeats::NEARER;
        Ok(other.is_none_or(|other| repeats::apart(self.level, shape, [b, other], least) > least))
    }

    fn pause(&mut self, paused: bool) {
        for hand in &mut self.hands {
            hand.standing.paused = paused;
        }
    }

    /// Does `job` into `out`, seen as samples by `samples`; `now` is the picture's bytes.
    fn whole<S: Lines>(
        &mut self,
        job: &Job<'_, S>,
        now: &[u8],
        samples: impl FnOnce(&mut [u8]) -> &mut [S],
        out: &mut Vec<u8>,
    ) -> Result<bool, Error> {
        let missing = job.missing;
        let [luma, _] = job.planes;
        let belongs = if luma.0.high < 2 {
            Belongs::After
        } else {
            film::belongs(self.level, luma, missing, &mut self.tallies)
        };
        if belongs == Belongs::After {
            return Ok(false);
        }
        // Every sample of it is written below, so what it held before doesn't matter.
        out.resize(now.len(), 0);
        let Self { level, hands, .. } = self;
        let [(luma, _), (chroma, _)] = job.planes;
        let (own, rest) = samples(out).split_at_mut(luma.wide * luma.high);
        let sharing = (luma.wide * luma.high / SHARE).clamp(1, hands.len());
        // Whole pairs of lines each, one of either field, so that each share's start with the same.
        let band = luma.high.div_ceil(2 * sharing) * 2;
        let chroma_band = chroma.high.div_ceil(2 * sharing) * 2;
        let bands = own.chunks_mut((luma.wide * band).max(1));
        let chroma_bands = rest.chunks_mut((chroma.wide * chroma_band).max(1));
        // A small picture's chroma may have fewer bands.
        let chroma_bands = chroma_bands
            .map(Some)
            .chain(std::iter::repeat_with(|| None));
        let shares = hands.iter_mut().zip(bands.zip(chroma_bands)).enumerate();
        let shares = shares.map(|(n, (hand, bands))| (n, hand, bands)).collect();
        share::among(shares, |(n, hand, (own, chroma_own)): Share<'_, S>| {
            let parts = [
                Some((own, n * band, &LUMA, 1)),
                chroma_own.map(|own| (own, n * chroma_band, &CHROMA, 2)),
            ];
            for (&(now, near), part) in job.planes.iter().zip(parts) {
                let Some((own, from, weights, step)) = part else {
                    continue;
                };
                let (high, wide) = (own.len() / now.wide.max(1), now.wide);
                let lines = own.chunks_exact_mut(wide.max(1)).enumerate();
                let lines = lines.map(|(y, line)| (from + y, line));
                // The field's own lines as they are, while they are at hand, and the missing ones.
                let lines = lines.filter_map(|(y, line)| {
                    if y % 2 == missing {
                        return Some((y, line));
                    }
                    line.copy_from_slice(now.line(y as isize));
                    None
                });
                match (belongs, near) {
                    // One line of chroma is of both fields.
                    _ if now.high < 2 => {
                        lines.for_each(|(y, line)| line.copy_from_slice(now.line(y as isize)));
                    }
                    (Belongs::Before, Near::Before(before)) => {
                        lines.for_each(|(y, line)| line.copy_from_slice(before.line(y as isize)));
                    }
                    _ => hand.lines(*level, (now, near), (weights, step), (from, high), lines),
                }
            }
        })?;
        Ok(true)
    }
}

/// A thread's part of a picture: its number, what it writes to on the way, and its lines of luma
/// and chroma.
type Share<'a, S> = (usize, &'a mut Hand, (&'a mut [S], Option<&'a mut [S]>));

impl Hand {
    /// Makes `lines` of a plane, each given with its place, the one two lines on from the last. They are of
    /// a share that starts at line `from` and is `high` lines.
    fn lines<'o, S: Lines + 'o>(
        &mut self,
        level: Level,
        (now, near): (Mirrored<'_, S>, Near<Mirrored<'_, S>>),
        (weights, step): (&Weights, usize),
        (from, high): (usize, usize),
        lines: impl Iterator<Item = (usize, &'o mut [S])>,
    ) {
        let Self {
            apart,
            spread,
            moved: [raw, moved],
            standing,
        } = self;
        for room in apart.iter_mut().chain(&mut *spread).chain([&mut *raw]) {
            room.clear();
            room.resize(now.wide, 0);
        }
        // By itself, a picture says nothing of movement, so all of it is taken to move.
        moved.clear();
        moved.resize(now.wide, u8::MAX);
        // Luma alone: a logo's detail is there, and chroma's lines are few.
        let mut held = (step == 1 && near.get().is_some()).then(|| {
            standing.room(high, now.wide);
            Held::new(now.wide)
        });
        // The first picture's other field is as far from its moment as one before it would be.
        let before = match near {
            Near::Before(before) => before,
            Near::After(_) | Near::Alone => now,
        };
        let mut next = None;
        for (y, out) in lines {
            let y = y as isize;
            let place = Place {
                y,
                from: from as isize,
                first: next.is_none(),
            };
            if let Some(other) = near.get() {
                // All but the last two lines around were around the line before this one too.
                let start = next.unwrap_or(y - 2);
                let new = (y + 3 - start) as usize;
                apart.rotate_left(new);
                for (room, y) in apart.iter_mut().skip(5 - new).zip(start..) {
                    S::differ(level, now.line(y), other.line(y), room);
                }
                next = Some(y + 3);
                if held.is_some() {
                    spread.rotate_left(new);
                    for (room, line) in spread.iter_mut().zip(&*apart).skip(5 - new) {
                        simd::spread(level, line, room);
                    }
                    let spread = spread.each_ref().map(Vec::as_slice);
                    standing.count(level, place, [now, before], spread);
                }
                let apart = apart.each_ref().map(Vec::as_slice);
                simd::moved(level, apart, step, raw, moved);
            }
            let near = plain::Near {
                own: [y - 3, y - 1, y + 1, y + 3].map(|y| now.line(y)),
                before: [y - 2, y, y + 2].map(|y| before.line(y)),
                after: [y - 2, y, y + 2].map(|y| now.line(y)),
            };
            let near = match &mut held {
                Some(held) => standing.hold(level, place, &near, (moved, held)),
                None => near,
            };
            S::line(level, &near, (moved, weights), step, (raw, out));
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
