//! Making the lines a picture lacks: of all of it, or of parts of it a line at a time, for whoever
//! reads them next to have them while they are at hand.

use std::ops::Range;

use pieria_core::{Error, Threads};

use crate::Near;
use crate::film::Belongs;
use crate::lying::Pair;
use crate::plain::Near as Around;
use crate::share;
use crate::simd::{self, Level, Lines};
use crate::standing::{Held, Place, Standing};
use crate::weights::{CHROMA, LUMA};

/// The luma samples worth a thread: far more work than starting one.
const SHARE: usize = 1 << 19;

/// What a picture is made of, and how.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Work<'p, S> {
    pub(crate) level: Level,
    /// Luma, then Cb and Cr in turns or each by itself.
    pub(crate) planes: [Pair<'p, S>; 3],
    pub(crate) pairs: bool,
    /// The first line missing: 1 or 0.
    pub(crate) missing: usize,
    /// What those lines are.
    pub(crate) belongs: Belongs,
    /// Whether what stands still is counted in this picture.
    pub(crate) counts: bool,
}

impl<'p, S: Lines> Work<'p, S> {
    /// How many samples the picture has.
    fn samples(&self) -> usize {
        self.planes.iter().map(|(now, _)| now.wide * now.high).sum()
    }

    /// Line `y` of `plane` where nothing has to be made for it: a line of the field that's kept, or of the
    /// picture before where that has the ones that belong to it.
    fn lent(&self, plane: usize, y: usize) -> Option<&'p [S]> {
        let (now, near) = self.planes.get(plane)?;
        // One line of chroma is of both fields.
        if y % 2 != self.missing || now.high < 2 {
            return Some(now.line(y as isize));
        }
        match (self.belongs, near) {
            (Belongs::Before, Near::Before(before)) => Some(before.line(y as isize)),
            _ => None,
        }
    }
}

/// A picture that isn't whole, before its missing lines are made.
#[derive(Debug)]
pub(crate) struct Job<'m, 'p, S> {
    work: Work<'p, S>,
    threads: Threads,
    hands: &'m mut Vec<Hand>,
}

/// Some rows of a plane put out: the first one's number, and their samples.
type Band<'o, S> = (usize, &'o mut [S]);

impl<'m, 'p, S: Lines> Job<'m, 'p, S> {
    pub(crate) fn new(work: Work<'p, S>, threads: Threads, hands: &'m mut Vec<Hand>) -> Self {
        Self {
            work,
            threads,
            hands,
        }
    }

    /// Puts all of the picture in `out`, whatever that held: as NV12, or with all of Cb and then all of Cr
    /// if `apart`, which only pictures given so come out as.
    pub(crate) fn samples(self, apart: bool, out: &mut [S]) -> Result<(), Error> {
        let Self {
            work,
            threads,
            hands,
        } = self;
        let [(luma, _), (cb, _), _] = work.planes;
        let (own, rest) = out.split_at_mut(luma.wide * luma.high);
        // Cb and Cr given apart are put in turns here.
        let joined = !work.pairs && !apart;
        let wide = if joined { 2 * cb.wide } else { cb.wide };
        let (first, second) = rest.split_at_mut(wide * cb.high);
        let sharing = (luma.wide * luma.high / SHARE).clamp(1, threads.get());
        // Whole pairs of lines each, one of either field, so that each share's start with the same.
        let band = luma.high.div_ceil(2 * sharing) * 2;
        let chroma_band = cb.high.div_ceil(2 * sharing) * 2;
        let ranges = (0..sharing).map(|n| n * band..luma.high.min((n + 1) * band));
        let mut bands = [
            own.chunks_mut((luma.wide * band).max(1)),
            first.chunks_mut((wide * chroma_band).max(1)),
            second.chunks_mut((wide * chroma_band).max(1)),
        ];
        let hands = self::share_out(hands, &ranges.collect::<Vec<_>>(), &work);
        let shares = hands.iter_mut().enumerate().map(|(n, hand)| {
            // A small picture's chroma may have fewer bands.
            let bands = bands.each_mut().map(|b| b.next().unwrap_or_default());
            let [luma, cb, cr] = bands;
            let starts = [n * band, n * chroma_band, n * chroma_band];
            (hand, starts.into_iter().zip([luma, cb, cr]).enumerate())
        });
        share::among(shares.collect(), |(hand, bands)| {
            hand.begin(&work);
            for (plane, band) in bands {
                match (plane, joined) {
                    (1, true) => hand.in_turns(&work, band),
                    _ => hand.band(&work, plane, band),
                }
            }
        })
    }
}

/// A picture of 8 bits that isn't whole, before its missing lines are made.
#[derive(Debug)]
pub struct Making<'m, 'p>(pub(crate) Job<'m, 'p, u8>);

impl<'m, 'p> Making<'m, 'p> {
    /// Puts all of the picture, scaled by nothing, in `out`, whatever that held: as NV12, or with all of
    /// Cb and then all of Cr if `apart`.
    pub fn whole(self, apart: bool, out: &mut Vec<u8>) -> Result<(), Error> {
        // Every sample of it is written, so what it held before doesn't matter.
        out.resize(self.0.work.samples(), 0);
        self.0.samples(apart, out)
    }

    /// What makes the lines of each part of the picture, for a thread each: `reaches` are the lines of
    /// luma that are asked for of each. Any parts make the same lines.
    pub fn parts(self, reaches: &[Range<usize>]) -> Vec<Maker<'m, 'p>> {
        let work = self.0.work;
        let hands = share_out(self.0.hands, reaches, &work);
        let maker = |hand: &'m mut Hand| {
            hand.begin(&work);
            Maker { hand, work }
        };
        hands.iter_mut().map(maker).collect()
    }
}

/// Makes the lines of a part of a picture, one at a time.
#[derive(Debug)]
pub struct Maker<'m, 'p> {
    hand: &'m mut Hand,
    work: Work<'p, u8>,
}

impl<'p> Maker<'_, 'p> {
    /// Line `y` of luma (`plane` 0), Cb (1) or Cr (2) where it lies, if nothing has to be made for it.
    pub fn lent(&self, plane: usize, y: usize) -> Option<&'p [u8]> {
        self.work.lent(plane, y)
    }

    /// Puts line `y` of `plane`, one that isn't lent, in `out`, which is as long. The lines of a plane are
    /// asked for from the first to the last, each once, as what stands still is counted on the way.
    pub fn make(&mut self, plane: usize, y: usize, out: &mut [u8]) {
        self.hand.make(&self.work, plane, y, out);
    }
}

/// What one thread writes to on the way.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hand {
    /// What is kept of each plane from one line to the next.
    lanes: [Lane; 3],
    /// Movement, on its way and done.
    raw: Vec<u8>,
    moved: Vec<u8>,
    /// What has stood still in its share of the luma so far.
    standing: Standing,
    /// The lines around one made, without what stands still beside it.
    held: Held,
}

/// The lines around the last one made in a plane.
#[derive(Debug, Clone, Default)]
struct Lane {
    /// How far apart the two pictures are on the five lines around the one made.
    apart: [Vec<u8>; 5],
    /// The same of the most beside each sample.
    spread: [Vec<u8>; 5],
    /// The line after those.
    next: Option<isize>,
}

/// Has as many of `hands` as there are `ranges` of luma's lines, each with what stood still so far in
/// its own, and gives them.
fn share_out<'h, S>(
    hands: &'h mut Vec<Hand>,
    ranges: &[Range<usize>],
    work: &Work<'_, S>,
) -> &'h mut [Hand] {
    let [(luma, _), ..] = &work.planes;
    hands.resize_with(hands.len().max(ranges.len()), Hand::default);
    let of = |hand: &Hand, range| hand.standing.holds(range, luma.wide);
    if !hands
        .iter()
        .zip(ranges)
        .all(|(hand, range)| of(hand, range))
    {
        let before: Vec<_> = hands
            .iter_mut()
            .map(|h| std::mem::take(&mut h.standing))
            .collect();
        for (hand, range) in hands.iter_mut().zip(ranges) {
            hand.standing = Standing::of(range.clone(), luma.wide, &before);
        }
    }
    hands.get_mut(..ranges.len()).unwrap_or_default()
}

impl Hand {
    /// Has every count of what stands still start again.
    pub(crate) fn restart(&mut self) {
        self.standing = Standing::default();
    }

    /// Has room for the lines of `work`, the first of each plane being asked for next.
    fn begin<S: Lines>(&mut self, work: &Work<'_, S>) {
        let wide = work.planes.iter().map(|(now, _)| now.wide);
        let wide = wide.max().unwrap_or(0);
        self.raw.resize(wide, 0);
        // By itself, a picture says nothing of movement, so all of it is taken to move.
        self.moved.clear();
        self.moved.resize(wide, u8::MAX);
        for (lane, (now, _)) in self.lanes.iter_mut().zip(&work.planes) {
            for room in lane.apart.iter_mut().chain(&mut lane.spread) {
                room.resize(now.wide, 0);
            }
            lane.next = None;
        }
    }

    /// Puts the lines of `plane` from line `from` on in `out`.
    fn band<S: Lines>(&mut self, work: &Work<'_, S>, plane: usize, (from, out): Band<'_, S>) {
        let wide = work.planes.get(plane).map_or(0, |(now, _)| now.wide);
        for (y, out) in (from..).zip(out.chunks_exact_mut(wide.max(1))) {
            match work.lent(plane, y) {
                Some(line) => out.copy_from_slice(line),
                None => self.make(work, plane, y, out),
            }
        }
    }

    /// Puts the lines of Cb and Cr, given apart, from line `from` on in `out` in turns.
    fn in_turns<S: Lines>(&mut self, work: &Work<'_, S>, (from, out): Band<'_, S>) {
        let [_, (cb, _), _] = &work.planes;
        let mut made = [(); 2].map(|()| vec![S::default(); cb.wide]);
        for (y, out) in (from..).zip(out.chunks_exact_mut((2 * cb.wide).max(1))) {
            let mut lines = [&[][..]; 2];
            for ((plane, made), line) in (1..).zip(&mut made).zip(&mut lines) {
                *line = match work.lent(plane, y) {
                    Some(line) => line,
                    None => {
                        self.make(work, plane, y, made);
                        made
                    }
                };
            }
            let [cb, cr] = lines;
            let pairs = out.as_chunks_mut::<2>().0.iter_mut();
            for ((pair, &cb), &cr) in pairs.zip(cb).zip(cr) {
                *pair = [cb, cr];
            }
        }
    }

    /// Makes the missing line `y` of `plane`, the one two lines on from the last.
    fn make<S: Lines>(&mut self, work: &Work<'_, S>, plane: usize, y: usize, out: &mut [S]) {
        let Self {
            lanes,
            raw,
            moved,
            standing,
            held,
        } = self;
        let (Some(&(now, near)), Some(lane)) = (work.planes.get(plane), lanes.get_mut(plane))
        else {
            return;
        };
        let (level, wide) = (work.level, now.wide);
        let (weights, step) = match (plane, work.pairs) {
            (0, _) => (&LUMA, 1),
            (_, pairs) => (&CHROMA, if pairs { 2 } else { 1 }),
        };
        let (Some(raw), Some(moved)) = (raw.get_mut(..wide), moved.get_mut(..wide)) else {
            return;
        };
        // The first picture's other field is as far from its moment as one before it would be.
        let before = match near {
            Near::Before(before) => before,
            Near::After(_) | Near::Alone => now,
        };
        let y = y as isize;
        // Luma alone: a logo's detail is there, and chroma's lines are few.
        let logos = plane == 0 && near.get().is_some();
        let goes_on = lane.next.filter(|&next| next == y + 1);
        let place = Place {
            y,
            first: goes_on.is_none(),
        };
        if let Some(other) = near.get() {
            // All but the last two lines around were around the line before this one too.
            let start = goes_on.unwrap_or(y - 2);
            let new = (y + 3 - start) as usize;
            let Lane {
                apart,
                spread,
                next,
            } = lane;
            apart.rotate_left(new);
            for (room, y) in apart.iter_mut().skip(5 - new).zip(start..) {
                S::differ(level, now.line(y), other.line(y), room);
            }
            *next = Some(y + 3);
            if logos {
                spread.rotate_left(new);
                for (room, line) in spread.iter_mut().zip(&*apart).skip(5 - new) {
                    simd::spread(level, line, room);
                }
                if work.counts {
                    let spread = spread.each_ref().map(Vec::as_slice);
                    standing.count(level, place, [now, before], spread);
                }
            }
            let apart = apart.each_ref().map(Vec::as_slice);
            simd::moved(level, apart, step, raw, moved);
        }
        let near = Around {
            own: [y - 3, y - 1, y + 1, y + 3].map(|y| now.line(y)),
            before: [y - 2, y, y + 2].map(|y| before.line(y)),
            after: [y - 2, y, y + 2].map(|y| now.line(y)),
        };
        let near = match logos {
            true => standing.hold(level, place, &near, (moved, held)),
            false => near,
        };
        S::line(level, &near, (moved, weights), step, (raw, out));
    }
}
