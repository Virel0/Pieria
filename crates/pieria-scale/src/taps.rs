//! Which source samples an output sample is made of, and what each counts for: the picture
//! shader's filters (`pieria-gpu/shaders/across.comp`) with their weights as integers.

use crate::Filter;

/// The most taps a filter has along an axis: Catmull-Rom's radius of 2 stretched sixteen times,
/// for luma at the places of chroma samples, reaches 32 samples each way, the two at its ends left
/// out as they count for nothing.
pub(crate) const MOST: usize = 64;

/// How far past a row's ends taps may reach.
pub(crate) const PAD: usize = 72;

/// Where a plane's samples lie among luma's, along an axis.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Grid {
    /// How many luma samples lie from one to the next: 1 for luma's own, 2 for 4:2:0's chroma.
    pub(crate) every: f64,
    /// How far the first sits from the first of luma's.
    pub(crate) first: f64,
}

impl Grid {
    /// Luma's own samples.
    pub(crate) const LUMA: Self = Self {
        every: 1.0,
        first: 0.0,
    };

    /// Chroma samples that sit `first` from the first of their block's luma samples.
    pub(crate) fn chroma(first: f32) -> Self {
        Self {
            every: 2.0,
            first: f64::from(first),
        }
    }
}

/// An axis: how the output's samples lie among the source's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Along {
    /// The source's samples.
    pub(crate) source: usize,
    /// The output's.
    pub(crate) count: usize,
    /// Luma samples of the source to one of the output.
    pub(crate) ratio: f64,
    /// Where the source's samples lie.
    pub(crate) from: Grid,
    /// Where the output's do.
    pub(crate) to: Grid,
}

impl Along {
    /// Where the output's sample `at` is among the source's.
    fn place(&self, at: usize) -> f64 {
        let luma = (self.to.every * at as f64 + self.to.first + 0.5) * self.ratio - 0.5;
        (luma - self.from.first) / self.from.every
    }

    /// How many times wider than on the source's samples the filter is.
    fn stretch(&self) -> f64 {
        (self.ratio * self.to.every / self.from.every).max(1.0)
    }
}

/// Each output sample's taps along an axis: as many for each.
#[derive(Debug, Clone)]
pub(crate) struct Taps {
    /// The first one's place in the source, which may be before its start.
    first: Vec<i32>,
    /// What each counts for, [`Taps::each`] for a sample.
    weights: Vec<i16>,
    each: usize,
    /// The same for the vector code, where four samples' taps lie close enough.
    fours: Vec<Four>,
    /// How many source samples each of those is past the one before, where nothing else differs between them:
    /// at ratios like 3 to 2.
    #[cfg(target_arch = "x86_64")]
    apart: Option<usize>,
}

/// Four output samples in a row, whose taps are read a pair at a time from eight source samples:
/// for each pair, the next two of all four.
#[derive(Debug, Clone, Default)]
pub(crate) struct Four {
    /// Where the first eight samples start, in a row padded with [`PAD`] samples: in 32 bits, so
    /// that a sum with it can't wrap, and one comparison tells whether a row holds all of them.
    pub(crate) first: u32,
    /// Which of their bytes go to the four pairs.
    pub(crate) places: [u8; 16],
    /// What each pair counts for, those after the last for nothing.
    pub(crate) weights: [[i16; 8]; PAIRS],
}

/// The most pairs of taps [`Four`] has: twice as many source samples as the output's have 8 taps
/// at most.
pub(crate) const PAIRS: usize = 4;

/// The source samples a [`Four`] may read.
pub(crate) const REACH: usize = 8 + 2 * (PAIRS - 1);

/// The filter's weight at distance `x`.
fn kernel(filter: Filter, x: f64) -> f64 {
    let x = x.abs();
    match filter {
        Filter::Bilinear => (1.0 - x).max(0.0),
        Filter::Bicubic if x < 1.0 => (1.5 * x - 2.5) * x * x + 1.0,
        Filter::Bicubic if x < 2.0 => ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0,
        Filter::Bicubic => 0.0,
    }
}

impl Taps {
    /// The taps of a filter across along `axis`, whose weights add up to `total`: with
    /// [`Taps::fours`] or else in multiples of eight.
    pub(crate) fn across(axis: &Along, filter: Filter, total: f64) -> Self {
        let mut taps = Self::new(axis, filter, total, 2);
        match taps.in_fours().filter(|fours| !fours.is_empty()) {
            Some(fours) if taps.each > 1 => {
                #[cfg(target_arch = "x86_64")]
                (taps.apart = alike(&fours));
                taps.fours = fours;
            }
            _ if taps.each > 1 => return Self::new(axis, filter, total, 8),
            _ => {}
        }
        taps
    }

    /// The output's samples four at a time but for the last few, if all lie close enough.
    fn in_fours(&self) -> Option<Vec<Four>> {
        let (firsts, _) = self.first.as_chunks::<4>();
        let weights = self.weights.chunks_exact(4 * self.each);
        firsts
            .iter()
            .zip(weights)
            .map(|(f, w)| four(f, w))
            .collect()
    }

    /// The taps along `axis`, whose weights add up to `total`: as many as the most any sample has,
    /// up to a multiple of `block`; but one alone where every sample falls on one of the source's.
    pub(crate) fn new(axis: &Along, filter: Filter, total: f64, block: usize) -> Self {
        let stretch = axis.stretch();
        let reach = stretch
            * match filter {
                Filter::Bilinear => 1.0,
                Filter::Bicubic => 2.0,
            };
        // Every sample strictly within the filter's reach.
        let span = |at: f64| {
            let first = (at - reach).floor() as i32 + 1;
            let last = (at + reach).ceil() as i32 - 1;
            (first, last.max(first))
        };
        let places = || (0..axis.count).map(|at| axis.place(at));
        // Only a filter as narrow as the samples lie counts none of the others then.
        let on_samples =
            stretch == 1.0 && places().enumerate().all(|(at, place)| place == at as f64);
        let counts = places().map(|at| {
            let (first, last) = span(at);
            (last - first) as usize + 1
        });
        let each = match on_samples {
            true => 1,
            false => counts.max().unwrap_or(1).next_multiple_of(block),
        };
        let mut taps = Self {
            first: Vec::with_capacity(axis.count),
            weights: Vec::with_capacity(axis.count * each),
            each,
            fours: Vec::new(),
            #[cfg(target_arch = "x86_64")]
            apart: None,
        };
        for (at, place) in places().enumerate() {
            if on_samples {
                taps.first.push(at as i32);
                taps.weights.push(total.round() as i16);
                continue;
            }
            let (first, last) = span(place);
            let weights = (first..=last).map(|t| kernel(filter, (f64::from(t) - place) / stretch));
            let sum: f64 = weights.clone().sum();
            let start = taps.weights.len();
            taps.first.push(first);
            taps.weights
                .extend(weights.map(|w| (w / sum * total).round() as i16));
            taps.weights.resize(start + each, 0);
            taps.settle(start, total);
        }
        taps
    }

    /// Has the weights from `start` on add up to `total`, what rounding left going to the largest.
    fn settle(&mut self, start: usize, total: f64) {
        let weights = self.weights.get_mut(start..).unwrap_or_default();
        let sum: i32 = weights.iter().map(|&w| i32::from(w)).sum();
        let left = total.round() as i32 - sum;
        if let Some(largest) = weights.iter_mut().max_by_key(|w| **w) {
            *largest = (i32::from(*largest) + left) as i16;
        }
    }

    /// How many output samples there are.
    pub(crate) fn len(&self) -> usize {
        self.first.len()
    }

    /// The taps a sample has: 1, or a multiple of the block they were made for.
    #[cfg(any(test, target_arch = "aarch64", target_arch = "x86_64"))]
    pub(crate) fn each(&self) -> usize {
        self.each
    }

    /// The output's samples four at a time, but for the last few: none where their taps lie too far
    /// apart.
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    pub(crate) fn fours(&self) -> &[Four] {
        &self.fours
    }

    /// The first of [`Taps::fours`] and how many source samples each is past the one before, where that is all
    /// that differs between them.
    #[cfg(target_arch = "x86_64")]
    pub(crate) fn alike(&self) -> Option<(&Four, usize)> {
        self.fours.first().zip(self.apart)
    }

    /// The first tap's place and the weights of output sample `at`.
    pub(crate) fn at(&self, at: usize) -> (i32, &[i16]) {
        let first = self.first.get(at).copied().unwrap_or(0);
        let start = at * self.each;
        let weights = self.weights.get(start..start + self.each);
        (first, weights.unwrap_or_default())
    }

    /// Each output sample's first tap, as its place in a row padded with [`PAD`] samples, and its
    /// weights.
    pub(crate) fn padded(&self) -> impl Iterator<Item = (usize, &[i16])> {
        let first = self.first.iter();
        first
            .map(|&f| usize::try_from(f + PAD as i32).unwrap_or(0))
            .zip(self.weights.chunks_exact(self.each))
    }
}

/// The four samples whose taps start at `firsts` and count for `weights`, if there are no more
/// pairs than [`PAIRS`] and two taps of each are among eight samples.
fn four(firsts: &[i32; 4], weights: &[i16]) -> Option<Four> {
    let [start, ..] = *firsts;
    let each = weights.len() / 4;
    let mut four = Four {
        first: u32::try_from(start + PAD as i32).ok()?,
        ..Four::default()
    };
    if each > 2 * PAIRS {
        return None;
    }
    let (places, _) = four.places.as_chunks_mut::<4>();
    for (sample, (place, first)) in places.iter_mut().zip(firsts).enumerate() {
        let from = u8::try_from(first - start).ok().filter(|&f| f <= 6)?;
        *place = [0, 1, 2, 3].map(|byte| 2 * from + byte);
        let (pairs, _) = weights.get(sample * each..)?.get(..each)?.as_chunks::<2>();
        for (to, pair) in four.weights.iter_mut().zip(pairs) {
            to.get_mut(2 * sample..2 * sample + 2)?
                .copy_from_slice(pair);
        }
    }
    Some(four)
}

/// How many source samples each of `fours` is past the one before, if that is all that differs between them.
#[cfg(target_arch = "x86_64")]
fn alike(fours: &[Four]) -> Option<usize> {
    let [first, second, ..] = fours else {
        return None;
    };
    let apart = second.first.checked_sub(first.first)?;
    let same = |(one, next): (&Four, &Four)| {
        next.first.checked_sub(one.first) == Some(apart)
            && (next.places, next.weights) == (first.places, first.weights)
    };
    let all = fours.iter().zip(fours.iter().skip(1)).all(same);
    all.then_some(apart as usize)
}
