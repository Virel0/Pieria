//! Scaling 4:2:0 pictures on the processor, from 8 or 10 bits a sample to 8, for machines
//! without a GPU to do it (`docs/decisions/processor-scaling.md`).
//!
//! A [`Scaler`] makes the pictures `pieria-gpu`'s picture shader makes of the same settings: the
//! same filters, stretched by the ratio when a picture shrinks, at the same places, with edges that
//! repeat their last sample, and the same change of matrix or tone mapping. The shader works in
//! floats, and this in integers, so a sample that falls near the middle between two values may come
//! out one apart. Tone mapping has tables for the shader's powers, and saturated colours that BT.709
//! doesn't have may come out a few apart.
//!
//! A row of the output is made in two steps: the source's rows around it are filtered down into
//! one row, which is then filtered across. In between, samples have 14 bits, a sign and the room
//! a filter's overshoot takes.

#![deny(unsafe_code)]

mod colour;
mod held;
mod plain;
mod plane;
mod share;
#[allow(unsafe_code)]
mod simd;
mod taps;
mod tone;
mod turn;
#[cfg(feature = "twins")]
#[doc(hidden)]
pub mod twins;

use std::ops::Range;

use pieria_core::{Error, Limits, Threads};

use colour::Coloured;
pub use colour::{Colour, Matrix, Transfer};
use plane::{Band, Plane, Scratch, Source};
use share::among;
use simd::Level;
pub use tone::Coding;
pub use turn::Turn;

/// The largest width or height a picture may have, in samples, as the picture shader's.
pub const MAX_SIDE: u32 = 16_384;

/// The most a picture may shrink along either axis, as the picture shader's.
pub const MAX_SHRINK: u32 = 8;

/// The luma samples, given and put out, that are worth a thread: far more work than starting one.
const SHARE: usize = 1 << 19;

/// How samples are resampled, as `pieria_gpu::picture::Filter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    /// A triangle of radius 1.
    Bilinear,
    /// Catmull-Rom's cubic, of radius 2.
    #[default]
    Bicubic,
}

/// The pictures that come in and those to put out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// The width and height of the pictures given, in luma samples.
    pub input: [u32; 2],
    /// Those of the pictures to put out, at 8 bits a sample.
    pub output: [u32; 2],
    /// The bits a sample has in the pictures given: 8 (NV12), or 10 or 12 in the high
    /// bits of 16 (P010, P012).
    pub depth: u8,
    /// Whether samples use the full range of their values, in both; but tone-mapped pictures come
    /// out in the narrow range.
    pub full_range: bool,
    /// How far right of and below the first luma sample of a block its chroma sample sits, in
    /// luma samples, in the pictures given and in those to put out.
    pub siting: [[f32; 2]; 2],
    /// The filter.
    pub filter: Filter,
    /// What happens to colours.
    pub colour: Colour,
}

/// A picture whose rows are read where they lie, such as a decoder's own, and not out of a copy of
/// all of it ([`Scaler::rows`]).
pub trait Rows: Sync {
    /// Writes row `y` of the picture's luma, or of its Cb and Cr in turns (`chroma`), to `out`, as
    /// long as the row: its samples as [`Settings::depth`] says they lie in a picture.
    fn row(&self, chroma: bool, y: usize, out: &mut [u8]);

    /// Row `y` of the picture's luma (`plane` 0), Cb (1) or Cr (2) where it lies, if the picture is
    /// of 8 bits and has it as one: read there it is neither copied nor taken out of turns.
    fn line(&self, plane: usize, y: usize) -> Option<&[u8]> {
        let _ = (plane, y);
        None
    }
}

/// A part of a picture of 8 bits for one thread to read, some of whose rows are made only as they're asked
/// for ([`Scaler::made`]): then they are in the processor's caches, and no more of them than a filter takes.
pub trait Making<'p>: Send {
    /// Row `y` of the picture's luma (`plane` 0), Cb (1) or Cr (2) where it lies, or none where it has to
    /// be made.
    fn lent(&self, plane: usize, y: usize) -> Option<&'p [u8]>;

    /// Makes row `y` of `plane` in `out`, which is as long. Each row that isn't lent is asked for once, those
    /// of a plane from the first to the last.
    fn make(&mut self, plane: usize, y: usize, out: &mut [u8]);
}

/// Scales pictures of one shape into those of another, one at a time.
#[derive(Debug, Clone)]
pub struct Scaler {
    way: Way,
    /// The bits of a sample in the source.
    depth: u8,
    /// The bytes of a picture given, and of one put out.
    sizes: [usize; 2],
    /// The bytes of luma in one given.
    luma: usize,
    level: Level,
    /// Whether Cb and Cr are put out apart.
    planes: bool,
    /// Whether samples are put out with 10 bits.
    deep: bool,
    /// What each thread writes to on the way, where colours are kept.
    hands: Vec<Scratch>,
}

/// How the output's samples come of the source's.
#[derive(Debug, Clone)]
enum Way {
    /// Each plane alone.
    Kept(Box<[Plane; 2]>),
    /// All three channels together, their colours changed.
    Coloured(Box<Coloured>),
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

impl Scaler {
    /// A scaler for pictures as `settings` say, given and put out, if `limits` allow them.
    pub fn new(settings: &Settings, limits: &Limits) -> Result<Self, Error> {
        Self::at(simd::level(), settings, limits)
    }

    /// The same, sharing each picture among `threads`, or among fewer where it's small and its
    /// colours are kept. Every count gives the same pictures.
    pub fn threaded(settings: &Settings, threads: Threads, limits: &Limits) -> Result<Self, Error> {
        let mut scaler = Self::on(simd::level(), settings, threads, limits)?;
        scaler.share(settings, threads);
        Ok(scaler)
    }

    /// A scaler that puts pictures out with 10 bits a sample, as P010, and not 8: their colours are
    /// kept.
    pub fn deep(settings: &Settings, limits: &Limits) -> Result<Self, Error> {
        Self::deep_at(simd::level(), settings, limits)
    }

    /// The same of [`Scaler::deep`] as [`Scaler::threaded`] is of [`Scaler::new`].
    pub fn deep_threaded(
        settings: &Settings,
        threads: Threads,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let mut scaler = Self::deep(settings, limits)?;
        scaler.share(settings, threads);
        Ok(scaler)
    }

    /// Has pictures whose colours are kept shared among as many of `threads` as have [`SHARE`]
    /// samples each.
    fn share(&mut self, settings: &Settings, threads: Threads) {
        if matches!(self.way, Way::Kept(_)) {
            let samples = |[w, h]: [u32; 2]| w as usize * h as usize;
            let worth = (samples(settings.input) + samples(settings.output)) / SHARE;
            self.set_hands(settings, worth.clamp(1, threads.get()));
        }
    }

    /// Has pictures whose colours are kept made in `hands` shares, at most one for each row of
    /// chroma.
    fn set_hands(&mut self, settings: &Settings, hands: usize) {
        let most = settings.output[1].div_ceil(2) as usize;
        self.hands
            .resize_with(hands.clamp(1, most), || Scratch::new(settings));
    }

    fn deep_at(level: Level, settings: &Settings, limits: &Limits) -> Result<Self, Error> {
        if settings.colour != Colour::Keep {
            return Err(Error::Unsupported {
                at: 0,
                what: "10 bits of a picture whose colours change",
            });
        }
        let mut scaler = Self::at(level, settings, limits)?;
        let [_, put_out] = &mut scaler.sizes;
        *put_out = limits.allocation(*put_out as u64 * 2, 0)?;
        scaler.way = Way::Kept(Box::new([false, true].map(|c| Plane::deep(settings, c))));
        scaler.deep = true;
        Ok(scaler)
    }

    fn at(level: Level, settings: &Settings, limits: &Limits) -> Result<Self, Error> {
        Self::on(level, settings, Threads::ONE, limits)
    }

    fn on(
        level: Level,
        settings: &Settings,
        threads: Threads,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let [input, output] = [settings.input, settings.output];
        let mut sides = input.into_iter().chain(output);
        if !matches!(settings.depth, 8 | 10 | 12) || sides.any(|s| s == 0 || s > MAX_SIDE) {
            return Err(invalid("a picture's size or depth"));
        }
        let mut sited = settings.siting.into_iter().flatten();
        if !sited.all(|s| (0.0..=1.0).contains(&s)) {
            return Err(invalid("a place for chroma samples"));
        }
        if !settings.colour.usable() {
            return Err(invalid("a matrix or a display"));
        }
        if (input.iter().zip(output)).any(|(&i, o)| i > o * MAX_SHRINK) {
            return Err(Error::Unsupported {
                at: 0,
                what: "a picture that shrinks more than eight times",
            });
        }
        let bytes = if settings.depth > 8 { 2 } else { 1 };
        let samples = |[w, h]: [u32; 2]| {
            let [w, h, cw, ch] = [w, h, w.div_ceil(2), h.div_ceil(2)].map(u64::from);
            w * h + 2 * cw * ch
        };
        let sizes = [
            limits.allocation(samples(input) * bytes as u64, 0)?,
            limits.allocation(samples(output), 0)?,
        ];
        Ok(Self {
            way: match Coloured::new(settings, threads.get()) {
                Some(coloured) => Way::Coloured(Box::new(coloured)),
                None => Way::Kept(Box::new([false, true].map(|c| Plane::kept(settings, c)))),
            },
            depth: settings.depth,
            luma: input[0] as usize * input[1] as usize * bytes,
            sizes,
            level,
            planes: false,
            deep: false,
            hands: vec![Scratch::new(settings)],
        })
    }

    /// Has the pictures from here on taken as `coding` says and not as Y'CbCr: PQ ones that are
    /// tone-mapped.
    pub fn code(&mut self, coding: &Coding) -> Result<(), Error> {
        match &mut self.way {
            Way::Coloured(coloured) => coloured.code(coding, self.depth),
            Way::Kept(_) => Err(tone::NOT_CODED),
        }
    }

    /// Has the pictures from here on put out as I420, with all of Cb and then all of Cr, or again as
    /// NV12, with both in turns. Says which: pictures whose colours change stay NV12, and those of 10
    /// bits P010.
    pub fn set_planes(&mut self, planes: bool) -> bool {
        self.planes = planes && !self.deep && matches!(self.way, Way::Kept(_));
        self.planes
    }

    /// Puts `picture`, scaled, in `out`, whatever that held.
    pub fn picture(&mut self, picture: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        let [given, _] = self.sizes;
        if picture.len() != given {
            return Err(invalid("a picture of another size than the scaler's"));
        }
        let (luma, chroma) = picture.split_at_checked(self.luma).unwrap_or_default();
        self.planes([luma, chroma].map(Source::Packed), out)
    }

    /// As [`Scaler::picture`] of `picture`, which has the size and depth given to the scaler; its
    /// rows are asked for by several threads where it's shared.
    pub fn rows(&mut self, picture: &dyn Rows, out: &mut Vec<u8>) -> Result<(), Error> {
        self.planes([Source::Rows(picture); 2], out)
    }

    /// The rows of luma that each part of a picture is asked for by [`Scaler::made`], none of them for a
    /// part that has nothing to do; no parts at all if that can't be asked, as the pictures given or put out
    /// have more than 8 bits, or their colours change.
    pub fn parts(&self) -> Option<Vec<Range<usize>>> {
        let Way::Kept(planes) = &self.way else {
            return None;
        };
        let [luma, chroma] = &**planes;
        let share = 2 * share_of(chroma.output(), self.hands.len());
        let parts = (0..self.hands.len()).map(|n| luma.reach(n * share..(n + 1) * share));
        (self.depth == 8 && !self.deep).then(|| parts.collect())
    }

    /// As [`Scaler::picture`] of a picture whose rows `parts` lend or make, each on a thread of its own: one
    /// for each of [`Scaler::parts`], in their order. Each row has as many samples as the scaler's pictures.
    pub fn made<'p, M: Making<'p>>(
        &mut self,
        parts: Vec<M>,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let [_, put_out] = self.sizes;
        let Way::Kept(planes) = &self.way else {
            return Err(invalid("parts of a picture whose colours change"));
        };
        if self.depth != 8 || self.deep || parts.len() != self.hands.len() {
            return Err(invalid("parts of a picture, or how many there are"));
        }
        out.resize(put_out, 0);
        let sizes = planes.each_ref().map(Plane::output);
        let shares = shares(out, sizes, (false, self.planes), &mut self.hands);
        let (apart, level) = (self.planes, self.level);
        let shares = shares.into_iter().zip(parts).collect();
        among(shares, |((scratch, bands), mut part)| {
            scratch.begin();
            for (plane, band) in planes.iter().zip(bands) {
                plane.scale_made(&mut part, (band, apart), scratch, level);
            }
        })
    }

    /// Puts the picture whose luma and chroma are given, scaled, in `out`.
    fn planes(&mut self, sources: [Source<'_>; 2], out: &mut Vec<u8>) -> Result<(), Error> {
        let [_, put_out] = self.sizes;
        out.resize(put_out, 0);
        let planes = match &mut self.way {
            Way::Kept(planes) => planes,
            Way::Coloured(coloured) => {
                return coloured.picture((sources, self.depth), out, self.level);
            }
        };
        let sizes = planes.each_ref().map(Plane::output);
        let shares = shares(out, sizes, (self.deep, self.planes), &mut self.hands);
        let (deep, apart, depth, level) = (self.deep, self.planes, self.depth, self.level);
        among(shares, |(scratch, bands)| {
            scratch.begin();
            for ((plane, source), band) in planes.iter().zip(sources).zip(bands) {
                match deep {
                    true => plane.scale_deep((source, depth), band, scratch, level),
                    false => plane.scale((source, depth), (band, apart), scratch, level),
                }
            }
        })
    }
}

/// How many of a plane's rows each of `hands` takes, but for the last ones.
fn share_of([_, high]: [usize; 2], hands: usize) -> usize {
    high.div_ceil(hands.max(1))
}

/// The rows of `out` in equal shares, one for each of `hands`: a band of luma and one of chroma, of
/// planes of `sizes`.
fn shares<'a>(
    out: &'a mut [u8],
    [[wide, high], [wide_chroma, high_chroma]]: [[usize; 2]; 2],
    (deep, apart): (bool, bool),
    hands: &'a mut [Scratch],
) -> Vec<(&'a mut Scratch, [Band<'a>; 2])> {
    let bytes = if deep { 2 } else { 1 };
    let share = share_of([wide_chroma, high_chroma], hands.len());
    let (luma, chroma) = out.split_at_mut(wide * high * bytes);
    let (of_cb, wide_chroma) = match apart {
        true => (chroma.len() / 2, wide_chroma / 2),
        false => (chroma.len(), wide_chroma),
    };
    let (cb, cr) = chroma.split_at_mut(of_cb);
    let mut lumas = luma.chunks_mut(2 * share * wide * bytes);
    let mut chromas = [cb, cr].map(|plane| plane.chunks_mut(share * wide_chroma * bytes));
    hands
        .iter_mut()
        .enumerate()
        .map(|(n, hand)| {
            let luma = [lumas.next().unwrap_or_default(), &mut []];
            let chroma = chromas.each_mut().map(|p| p.next().unwrap_or_default());
            (hand, [(2 * n * share, luma), (n * share, chroma)])
        })
        .collect()
}

#[cfg(test)]
mod tests;
