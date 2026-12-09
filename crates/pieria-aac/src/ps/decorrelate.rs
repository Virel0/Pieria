//! Parametric stereo's decorrelated signal, as `docs/observations/aac-ps-decorrelate.md`
//! measured it: each hybrid band and each whole subband up to 22 runs through an all-pass
//! chain (a delay of 2 slots, then three all-pass links), turned by its frequency; subbands 23
//! to 34 are delayed by 14 slots and the rest by 1. A transient gain per parameter band, from
//! the band's power, scales the result where the power falls fast.
//!
//! In the 10- and 20-band split, two pairs of subband 0's hybrid bands (2 and 5, 3 and 4)
//! follow one band through one filter and are taken as their sum: their power is the sum's.

mod lanes;
mod piece;

use crate::ps::hybrid::{MAX_HYBRID, Split, hybrid_band, subband_band};
use crate::sbr::qmf::{Complex, SLOTS, SUBBANDS};
use crate::tables::{
    PS_DECORRELATE_CENTRES_20, PS_DECORRELATE_CENTRES_34, PS_DECORRELATE_LAST_ALLPASS,
    PS_DECORRELATE_LINKS, PS_DECORRELATE_LONG, PS_DECORRELATE_SHORT, PS_DECORRELATE_SHORT_FROM,
    PS_DECORRELATE_SLOPE, PS_DECORRELATE_TURN,
};
use lanes::Lanes;

/// Slots of input each channel keeps: enough for the longest delay, 14.
const HISTORY: usize = 16;
/// Slots each all-pass link keeps: enough for the longest link, 5.
const LINK_HISTORY: usize = 8;
/// All-pass links in a chain.
const LINKS: usize = 3;
/// The most channels: the 34-band split's 32 hybrid bands and subbands 5 to 63.
const MAX_CHANNELS: usize = MAX_HYBRID + SUBBANDS;
/// The most parameter bands transients are tracked in.
const MAX_BANDS: usize = 34;
/// The order of the 10- and 20-band split's hybrid bands in ffmpeg's state, which shows when
/// a grid change it doesn't see moves the state to the other split (a summed pair under its
/// first band); the 34-band split's is the bands' own.
const ORDER_20: [u8; 12] = [6, 7, 0, 1, 2, 3, 9, 8, 10, 11, 4, 5];

/// Where a channel reads its input and writes its output.
#[derive(Debug, Clone, Copy)]
enum Source {
    /// A hybrid band, or the sum of two (the output goes to the first).
    Hybrid(usize, Option<usize>),
    /// A whole subband.
    Subband(usize),
}

/// What a channel's filter does.
#[derive(Debug, Clone, Copy)]
enum Filter {
    /// The delay before the links, turned, then each link's turn and coefficient.
    AllPass(Complex, [(Complex, f32); LINKS]),
    /// A plain delay in slots.
    Delay(usize),
}

/// One signal decorrelated on its own: its source, filter, parameter band and state.
#[derive(Debug, Clone)]
struct Channel {
    source: Source,
    filter: Filter,
    band: usize,
    history: [Complex; HISTORY],
    links: [[Complex; LINK_HISTORY]; LINKS],
}

/// The transient gain's state in one parameter band.
#[derive(Debug, Clone, Copy, Default)]
struct Transient {
    peak: f32,
    excess: f32,
    smooth: f32,
}

impl Transient {
    /// Takes one slot's power and gives that slot's gain: [`Decorrelator::slots`] does this
    /// for every band at once.
    #[cfg(test)]
    fn gain(&mut self, power: f32) -> f32 {
        let (decay, smoothing, ratio) = crate::tables::PS_TRANSIENT;
        self.peak = flush((decay as f32 * self.peak).max(power));
        self.excess = flush(self.excess + smoothing as f32 * (self.peak - power - self.excess));
        self.smooth = flush(self.smooth + smoothing as f32 * (power - self.smooth));
        let limit = ratio as f32 * self.excess;
        if limit > self.smooth {
            self.smooth / limit
        } else {
            1.0
        }
    }
}

/// The decorrelator for one split, carrying its filters' and transients' state from frame to
/// frame.
#[derive(Debug, Clone)]
pub struct Decorrelator {
    split: Split,
    /// The all-pass channels, then the delayed ones.
    channels: Vec<Channel>,
    /// How many channels are all-pass, and how many of those are hybrid bands.
    all_pass: usize,
    hybrid: usize,
    /// The whole subbands' parameter bands as runs: each band, its first subband and the one
    /// past its last.
    runs: Vec<(usize, usize, usize)>,
    /// The delayed subbands as runs of one delay: the delay, the first subband and the one
    /// past the last.
    delays: Vec<(usize, usize, usize)>,
    transients: [Transient; MAX_BANDS],
    slot: usize,
    /// The all-pass channels' lanes and the working values of a call.
    lanes: Box<Lanes>,
}

fn turn(x: f64, units: f64) -> Complex {
    let (sin, cos) = (-std::f64::consts::PI * x * units).sin_cos();
    Complex {
        re: cos as f32,
        im: sin as f32,
    }
}

/// The all-pass chain of a channel centred at `x` subbands, its links' coefficients scaled by
/// `scale`.
fn all_pass(x: f64, scale: f64) -> Filter {
    let mut links = [(Complex::default(), 0.0f32); LINKS];
    for (link, &(_, a, units)) in links.iter_mut().zip(&PS_DECORRELATE_LINKS) {
        *link = (turn(x, units), (a * scale) as f32);
    }
    Filter::AllPass(turn(x, PS_DECORRELATE_TURN), links)
}

impl Decorrelator {
    /// A decorrelator for `split`, every state silent.
    pub fn new(split: Split) -> Self {
        let (bands, centres): (usize, &[i16]) = match split {
            Split::Twenty => (20, &PS_DECORRELATE_CENTRES_20),
            Split::ThirtyFour => (34, &PS_DECORRELATE_CENTRES_34),
        };
        let channel = |source, filter, band| Channel {
            source,
            filter,
            band,
            history: [Complex::default(); HISTORY],
            links: [[Complex::default(); LINK_HISTORY]; LINKS],
        };
        let mut channels = Vec::with_capacity(MAX_CHANNELS);
        let hybrid = split.hybrid_bands();
        let mut taken = [false; MAX_HYBRID];
        let order = match split {
            Split::Twenty => ORDER_20.get(..hybrid).unwrap_or_default(),
            Split::ThirtyFour => &[],
        };
        let rest = (0..hybrid).filter(|j| !order.contains(&(*j as u8)));
        for j in order.iter().map(|&j| usize::from(j)).chain(rest) {
            if taken.get(j).copied().unwrap_or(true) {
                continue;
            }
            let centre = centres.get(j).copied().unwrap_or_default();
            let band = hybrid_band(bands, j);
            // Another hybrid band of the same subband, band and centre is summed with this one.
            let pair = (j + 1..hybrid).find(|&i| {
                split.subband_of(i) == split.subband_of(j)
                    && hybrid_band(bands, i) == band
                    && centres.get(i) == Some(&centre)
            });
            if let Some(slot) = pair.and_then(|i| taken.get_mut(i)) {
                *slot = true;
            }
            let x = f64::from(centre) / 24.0;
            channels.push(channel(Source::Hybrid(j, pair), all_pass(x, 1.0), band));
        }
        let hybrid_channels = channels.len();
        let first = split.subbands();
        for k in first..SUBBANDS {
            let filter = if k <= PS_DECORRELATE_LAST_ALLPASS {
                let scale = 1.0 - PS_DECORRELATE_SLOPE * (k - first) as f64;
                all_pass(k as f64 + 0.5, scale)
            } else if k < PS_DECORRELATE_SHORT_FROM {
                Filter::Delay(PS_DECORRELATE_LONG)
            } else {
                Filter::Delay(PS_DECORRELATE_SHORT)
            };
            channels.push(channel(Source::Subband(k), filter, subband_band(bands, k)));
        }
        let all_pass = channels
            .iter()
            .take_while(|c| matches!(c.filter, Filter::AllPass(..)))
            .count();
        let lanes = Box::new(Lanes::new(channels.get(..all_pass).unwrap_or_default()));
        let mut runs: Vec<(usize, usize, usize)> = Vec::with_capacity(MAX_BANDS);
        let mut delays: Vec<(usize, usize, usize)> = Vec::with_capacity(2);
        for c in channels.iter().skip(hybrid_channels) {
            let Source::Subband(k) = c.source else {
                continue;
            };
            extend(&mut runs, c.band, k);
            if let Filter::Delay(d) = c.filter {
                extend(&mut delays, d, k);
            }
        }
        Self {
            split,
            channels,
            all_pass,
            hybrid: hybrid_channels,
            runs,
            delays,
            transients: [Transient::default(); MAX_BANDS],
            slot: 0,
            lanes,
        }
    }

    /// The same decorrelator moved to `split` without starting again: each channel's state,
    /// by its place in the list, and each band's transient state stay.
    pub fn resplit(&mut self, split: Split) {
        let mut next = Self::new(split);
        for (to, from) in next.channels.iter_mut().zip(&self.channels) {
            to.history = from.history;
            to.links = from.links;
            // ffmpeg keeps each link's state as (1 - a^2) times this one, a the link's
            // coefficient: taken by a link of another coefficient, it reads differently.
            if let (Filter::AllPass(_, old), Filter::AllPass(_, new)) = (from.filter, to.filter) {
                for ((w, &(_, a)), &(_, b)) in to.links.iter_mut().zip(&old).zip(&new) {
                    let k = (1.0 - a * a) / (1.0 - b * b);
                    for c in w.iter_mut() {
                        *c = Complex {
                            re: c.re * k,
                            im: c.im * k,
                        };
                    }
                }
            }
        }
        next.transients = self.transients;
        next.slot = self.slot;
        *self = next;
    }

    /// The split this decorrelates.
    pub fn split(&self) -> Split {
        self.split
    }

    /// Decorrelates slots: `hybrid` holds each slot's hybrid bands (as `Hybrid::analysis`
    /// makes them) and `subbands` its subbands, of which those the split takes are ignored.
    /// `out_hybrid` and `out_subbands` get the decorrelated signal in the same places; a summed
    /// pair's output is in its first hybrid band and the second is 0, so joining the hybrid
    /// bands gives the decorrelated subbands.
    pub fn slots(
        &mut self,
        hybrid: &[[Complex; MAX_HYBRID]],
        subbands: &[[Complex; SUBBANDS]],
        out_hybrid: &mut [[Complex; MAX_HYBRID]],
        out_subbands: &mut [[Complex; SUBBANDS]],
    ) {
        self.slots_inlined(hybrid, subbands, out_hybrid, out_subbands);
    }

    /// [`Decorrelator::slots`] inlined into its caller: `crate::simd`'s twin, which it compiles
    /// a second time for AVX2.
    #[inline(always)]
    pub(crate) fn slots_inlined(
        &mut self,
        hybrid: &[[Complex; MAX_HYBRID]],
        subbands: &[[Complex; SUBBANDS]],
        out_hybrid: &mut [[Complex; MAX_HYBRID]],
        out_subbands: &mut [[Complex; SUBBANDS]],
    ) {
        let n = hybrid.len().min(subbands.len());
        let n = n.min(out_hybrid.len()).min(out_subbands.len());
        let pieces = hybrid.chunks(SLOTS).zip(subbands.chunks(SLOTS));
        let outputs = out_hybrid
            .chunks_mut(SLOTS)
            .zip(out_subbands.chunks_mut(SLOTS));
        for (i, ((h, s), (oh, os))) in pieces.zip(outputs).enumerate() {
            self.piece(h, s, oh, os, i + 1 == n.div_ceil(SLOTS));
        }
        // Once a call rather than at every store: the links' loop stays as it was. The lanes
        // flush the all-pass channels' after the call's last slots; a call of none flushes
        // them here, and the lanes take them again. The delayed channels' never need it: they
        // change only at a resplit, which copies them unscaled from links flushed by the call
        // before or from other delayed channels' (it scales only links that stay all-pass).
        if n == 0 {
            for c in self
                .channels
                .iter_mut()
                .flat_map(|c| c.links.iter_mut().flatten())
            {
                c.re = flush(c.re);
                c.im = flush(c.im);
            }
            self.lanes.current = false;
        }
    }
}

/// Adds subband `k` to `runs` under `key`: to the last run where it holds `key` and ends at
/// `k`, else as a run of its own.
fn extend(runs: &mut Vec<(usize, usize, usize)>, key: usize, k: usize) {
    match runs.last_mut() {
        Some((b, _, end)) if *b == key && *end == k => *end = k + 1,
        _ => runs.push((key, k, k + 1)),
    }
}

/// A channel's input in one slot.
fn input(
    source: Source,
    hybrid: &[Complex; MAX_HYBRID],
    subbands: &[Complex; SUBBANDS],
) -> Complex {
    let get = |j: usize| hybrid.get(j).copied().unwrap_or_default();
    match source {
        Source::Hybrid(j, None) => get(j),
        Source::Hybrid(j, Some(i)) => {
            let (a, b) = (get(j), get(i));
            Complex {
                re: a.re + b.re,
                im: a.im + b.im,
            }
        }
        Source::Subband(k) => subbands.get(k).copied().unwrap_or_default(),
    }
}

/// `x`, or 0 where it is subnormal (not 0 and below `f32::MIN_POSITIVE`, about 1.2e-38). In
/// silence the links' and transients' states fall towards 0 but settle on the smallest
/// subnormals, where rounding keeps a product with a factor above one half from falling
/// further; arithmetic on subnormals is many times slower on some processors, so a stream
/// that went quiet would decode that much slower from then on.
fn flush(x: f32) -> f32 {
    // Subnormal: exponent bits 0, fraction bits not, so the magnitude's bits less one fall
    // below the fraction's mask; written so, rather than `is_subnormal`, it compiles to a
    // compare and a select the compiler can run on vectors.
    if (x.to_bits() & 0x7fff_ffff).wrapping_sub(1) < 0x007f_ffff {
        0.0
    } else {
        x
    }
}

#[cfg(test)]
fn mul(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re * b.re - a.im * b.im,
        im: a.re * b.im + a.im * b.re,
    }
}

impl Channel {
    /// Takes one slot's input and gives its filter's output; `slot` counts slots from the
    /// stream's start. [`Decorrelator::slots`] does this for every channel at once.
    #[cfg(test)]
    fn step(&mut self, x: Complex, slot: usize) -> Complex {
        let at = |len: usize, back: usize| (slot + len - back % len) % len;
        if let Some(h) = self.history.get_mut(at(HISTORY, 0)) {
            *h = x;
        }
        let past = |d: usize| {
            self.history
                .get(at(HISTORY, d))
                .copied()
                .unwrap_or_default()
        };
        match self.filter {
            Filter::Delay(d) => past(d),
            Filter::AllPass(first, links) => {
                let mut v = mul(first, past(crate::tables::PS_DECORRELATE_DELAY));
                for ((w, &(q, a)), &(m, _, _)) in
                    self.links.iter_mut().zip(&links).zip(&PS_DECORRELATE_LINKS)
                {
                    let back = mul(q, w.get(at(LINK_HISTORY, m)).copied().unwrap_or_default());
                    let now = Complex {
                        re: v.re + a * back.re,
                        im: v.im + a * back.im,
                    };
                    if let Some(slot) = w.get_mut(at(LINK_HISTORY, 0)) {
                        *slot = now;
                    }
                    v = Complex {
                        re: back.re - a * now.re,
                        im: back.im - a * now.im,
                    };
                }
                v
            }
        }
    }
}

#[cfg(test)]
mod tests;
