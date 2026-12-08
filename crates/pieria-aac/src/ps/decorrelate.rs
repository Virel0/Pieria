//! Parametric stereo's decorrelated signal, as `docs/observations/aac-ps-decorrelate.md`
//! measured it: each hybrid band and each whole subband up to 22 runs through an all-pass
//! chain (a delay of 2 slots, then three all-pass links), turned by its frequency; subbands 23
//! to 34 are delayed by 14 slots and the rest by 1. A transient gain per parameter band, from
//! the band's power, scales the result where the power falls fast.
//!
//! In the 10- and 20-band split, two pairs of subband 0's hybrid bands (2 and 5, 3 and 4)
//! follow one band through one filter and are taken as their sum: their power is the sum's.

use crate::ps::hybrid::{MAX_HYBRID, Split, hybrid_band, subband_band};
use crate::sbr::qmf::{Complex, SUBBANDS};
use crate::tables::{
    PS_DECORRELATE_CENTRES_20, PS_DECORRELATE_CENTRES_34, PS_DECORRELATE_DELAY,
    PS_DECORRELATE_LAST_ALLPASS, PS_DECORRELATE_LINKS, PS_DECORRELATE_LONG, PS_DECORRELATE_SHORT,
    PS_DECORRELATE_SHORT_FROM, PS_DECORRELATE_SLOPE, PS_DECORRELATE_TURN, PS_TRANSIENT,
};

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
    /// Takes one slot's power and gives that slot's gain.
    fn gain(&mut self, power: f32) -> f32 {
        let (decay, smoothing, ratio) = PS_TRANSIENT;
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
    channels: Vec<Channel>,
    transients: [Transient; MAX_BANDS],
    slot: usize,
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
        Self {
            split,
            channels,
            transients: [Transient::default(); MAX_BANDS],
            slot: 0,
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
        let slots = hybrid
            .iter()
            .zip(subbands)
            .zip(out_hybrid.iter_mut().zip(out_subbands.iter_mut()));
        for ((h, s), (oh, os)) in slots {
            *oh = [Complex::default(); MAX_HYBRID];
            *os = [Complex::default(); SUBBANDS];
            // Each channel's input, read once for its power and its filter.
            let mut inputs = [Complex::default(); MAX_CHANNELS];
            let mut power = [0.0f32; MAX_BANDS];
            for (c, x) in self.channels.iter().zip(&mut inputs) {
                *x = input(c.source, h, s);
                if let Some(p) = power.get_mut(c.band) {
                    *p += x.re * x.re + x.im * x.im;
                }
            }
            let mut gains = [1.0f32; MAX_BANDS];
            for ((g, t), &p) in gains.iter_mut().zip(&mut self.transients).zip(&power) {
                *g = t.gain(p);
            }
            for (c, &x) in self.channels.iter_mut().zip(&inputs) {
                let y = c.step(x, self.slot);
                let g = gains.get(c.band).copied().unwrap_or(1.0);
                let target = match c.source {
                    Source::Hybrid(j, _) => oh.get_mut(j),
                    Source::Subband(k) => os.get_mut(k),
                };
                if let Some(t) = target {
                    *t = Complex {
                        re: g * y.re,
                        im: g * y.im,
                    };
                }
            }
            self.slot = self.slot.wrapping_add(1);
        }
        // Once a call rather than at every store: the links' loop stays as it was.
        for c in self
            .channels
            .iter_mut()
            .flat_map(|c| c.links.iter_mut().flatten())
        {
            c.re = flush(c.re);
            c.im = flush(c.im);
        }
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
    if x.is_subnormal() { 0.0 } else { x }
}

fn mul(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re * b.re - a.im * b.im,
        im: a.re * b.im + a.im * b.re,
    }
}

impl Channel {
    /// Takes one slot's input and gives its filter's output; `slot` counts slots from the
    /// stream's start.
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
                let mut v = mul(first, past(PS_DECORRELATE_DELAY));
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
