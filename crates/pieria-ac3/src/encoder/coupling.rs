//! Channel coupling (ETSI TS 102 366, 6.4, and the guidance of 7.2.4 and 7.2.5): above a
//! frequency, the coupled channels share one coupling channel, and each sends only a coordinate
//! per band, the square root of its power over the coupling channel's, which the decoder
//! multiplies the coupling channel by to rebuild it.
//!
//! Each frame decides afresh, as 7.2.4.2's advanced encoder may:
//!
//! - **Which channels**: the most full-bandwidth channels that switch to short blocks in the
//!   same blocks, if two or more, so that no channel's short transforms are mixed with another's
//!   long ones; those that never switch win a tie.
//! - **From where**: coupling ends with the channels' bandwidth, rounded up to a sub-band, and
//!   begins at the lowest sub-band, down to [`LOWEST`], from which every band can be coupled
//!   losing at most half of what unrelated channels would lose: `1 − 1/√n` of each channel's
//!   power, for `n` channels, measured over the frame. Channels that share little in the high
//!   bands aren't coupled at all.
//! - **How**: the coupling channel is the coupled channels' average, each band's channels signed
//!   so they don't cancel. In 2/0 mode the right channel's sign is sent as the band's phase flag;
//!   in other modes it is the encoder's alone, as 7.2.5.1 allows, and such a band fails the test
//!   above. Coordinates are measured over the whole frame and sent once, in block 0.
//!
//! Coupling is on in all six blocks or none, with the same channels and range, so only block 0
//! sends a strategy. The bands are table E.1.12's, the structure E-AC-3 starts from.

use super::exponents::{Role, extract};
use super::frame::{Analysis, BLOCKS};
use super::strategy::{self, Choice, Plan};
use super::syntax::Shape;
use crate::allocation::BINS;
use crate::state::{MAX_FULL, SUB_BANDS};

mod coordinates;
mod sums;

pub(crate) use coordinates::{Coordinates, quantize};
use sums::Sums;

/// The lowest sub-band coupling begins at: 5.7 kHz at 48 kHz. Lower beginnings measured no
/// better.
pub(crate) const LOWEST: usize = 2;

/// The highest sub-band coupling can begin at, as `cplbegf`'s four bits say.
const HIGHEST: usize = 15;

/// `cplfleak` and `cplsleak`: the coupling channel's masking starts from the lowest leak, so it
/// gets the most bits.
pub(crate) const LEAK: (u8, u8) = (0, 0);

/// The first bin of coupling sub-band 0 (table 6.24).
const FIRST_BIN: usize = 37;

/// Bins in a coupling sub-band.
const SUB_BAND_BINS: usize = 12;

/// Table E.1.12's band structure, by sub-band: whether each joins the band below it.
const STRUCTURE: [bool; SUB_BANDS] = [
    false, false, false, false, false, false, false, false, true, false, true, true, false, true,
    true, true, true, true,
];

/// The coupling sub-band a channel ending at bin `end` couples up to: the sub-band after the
/// last, rounded up.
pub(crate) fn end_for(end: usize) -> usize {
    end.saturating_sub(FIRST_BIN).div_ceil(SUB_BAND_BINS)
}

/// Where a frame couples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Range {
    /// `cplbegf`: the first sub-band.
    pub(crate) begin: usize,
    /// The sub-band after the last: `cplendf` + 3.
    pub(crate) end: usize,
}

impl Range {
    /// The coupling channel's first bin.
    pub(crate) fn start_bin(&self) -> usize {
        FIRST_BIN + SUB_BAND_BINS * self.begin
    }

    /// The bin after the coupling channel's last.
    pub(crate) fn end_bin(&self) -> usize {
        FIRST_BIN + SUB_BAND_BINS * self.end
    }

    /// How many sub-bands.
    pub(crate) fn sub_bands(&self) -> usize {
        self.end.saturating_sub(self.begin)
    }

    /// `cplbndstrc` of sub-band `sub` counted from the first: whether it joins the band before.
    pub(crate) fn joins(&self, sub: usize) -> bool {
        sub > 0 && STRUCTURE.get(self.begin + sub).copied().unwrap_or(false)
    }

    /// Each band's first bin and the bin after its last, in order.
    pub(crate) fn bands(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut sub = 0;
        let count = self.sub_bands();
        std::iter::from_fn(move || {
            if sub >= count {
                return None;
            }
            let first = sub;
            sub += 1;
            while sub < count && self.joins(sub) {
                sub += 1;
            }
            let bin = |s: usize| self.start_bin() + SUB_BAND_BINS * s;
            Some((bin(first), bin(sub)))
        })
    }

    /// How many bands.
    pub(crate) fn band_count(&self) -> usize {
        self.bands().count()
    }
}

/// A frame's coupling.
#[derive(Debug, Clone)]
pub(crate) struct Coupling {
    pub(crate) in_use: bool,
    /// `chincpl` of each full-bandwidth channel.
    pub(crate) channels: [bool; MAX_FULL],
    /// The sub-band after the last that the stream couples up to, if it may couple.
    pub(crate) end: Option<usize>,
    pub(crate) range: Range,
    /// `phsflginu`, and each band's `phsflg`.
    pub(crate) phase_in_use: bool,
    pub(crate) phase: [bool; SUB_BANDS],
    /// Each channel's coordinates.
    pub(crate) coordinates: [Coordinates; MAX_FULL],
    /// The coupling channel's coefficients by block.
    pub(crate) coefficients: [[f32; BINS]; BLOCKS],
    /// Each block's own exponents, shifted down so its first bin is at 1, as
    /// [`strategy::plan_as`] takes them.
    pub(crate) raw: [[u8; BINS]; BLOCKS],
    pub(crate) plan: Plan,
    /// The exponents in force in each block at their own bins, as the decoder will have them.
    pub(crate) exponents: [[u8; BINS]; BLOCKS],
}

impl Coupling {
    /// Not in use; frames may couple up to sub-band `end`, if there is one.
    pub(crate) fn new(end: Option<usize>) -> Self {
        Self {
            in_use: false,
            channels: [false; MAX_FULL],
            end: end.filter(|&end| end > LOWEST),
            range: Range { begin: 0, end: 0 },
            phase_in_use: false,
            phase: [false; SUB_BANDS],
            coordinates: [Coordinates::default(); MAX_FULL],
            coefficients: [[0.0; BINS]; BLOCKS],
            raw: [[0; BINS]; BLOCKS],
            plan: Plan::default(),
            exponents: [[0; BINS]; BLOCKS],
        }
    }

    /// Whether full-bandwidth channel `ch` is coupled in this frame.
    pub(crate) fn has(&self, ch: usize) -> bool {
        self.in_use && self.channels.get(ch).copied().unwrap_or(false)
    }

    /// The first full-bandwidth channel in coupling, after whose mantissas the coupling
    /// channel's come.
    pub(crate) fn first(&self) -> Option<usize> {
        (0..MAX_FULL).find(|&ch| self.has(ch))
    }

    /// The coupled channels, in order, and how many.
    fn coupled(&self) -> ([usize; MAX_FULL], usize) {
        let mut list = [0; MAX_FULL];
        let mut n = 0;
        for ch in (0..MAX_FULL).filter(|&ch| self.has(ch)) {
            if let Some(slot) = list.get_mut(n) {
                *slot = ch;
                n += 1;
            }
        }
        (list, n)
    }
}

/// Decides whether the frame in `a` couples, which channels and from where; `allowed` is false
/// for a frame that mustn't.
pub(crate) fn choose(a: &mut Analysis, shape: &Shape, allowed: bool) {
    let c = &mut a.cpl;
    c.channels = [false; MAX_FULL];
    c.in_use = false;
    let Some(end) = c.end.filter(|_| allowed && shape.acmod >= 2) else {
        return;
    };
    let patterns = a.blksw.get(..shape.full).unwrap_or_default();
    let mut best: Option<(usize, &[bool; BLOCKS])> = None;
    for pattern in patterns {
        let count = patterns.iter().filter(|&p| p == pattern).count();
        let better = best.is_none_or(|(n, chosen)| {
            count > n || count == n && !pattern.contains(&true) && chosen.contains(&true)
        });
        if better {
            best = Some((count, pattern));
        }
    }
    let Some((_, &chosen)) = best.filter(|&(n, _)| n >= 2) else {
        return;
    };
    for (on, pattern) in c.channels.iter_mut().zip(patterns) {
        *on = *pattern == chosen;
    }
    c.in_use = true;
    match lowest(&a.coefficients, c, end) {
        Some(begin) => c.range = Range { begin, end },
        None => c.in_use = false,
    }
}

/// The lowest sub-band coupling can begin at, every band from there to `end` losing no more
/// than the share allowed; `None` if not even the top band can be coupled. Moving the
/// beginning down one sub-band changes only the lowest band, so each step checks that one.
fn lowest(coefficients: &[[[f32; BINS]; BLOCKS]], c: &Coupling, end: usize) -> Option<usize> {
    let (list, n) = c.coupled();
    let coupled = list.get(..n).unwrap_or_default();
    let allowed = 1.0 - 1.0 / (n as f32).sqrt();
    let mut found = None;
    // `cplbegf` has four bits.
    for begin in (LOWEST..end.min(HIGHEST + 1)).rev() {
        let range = Range { begin, end };
        let Some(band) = range.bands().next() else {
            break;
        };
        let sums = Sums::new(coefficients, coupled, band);
        if sums.loss(&sums.signs(), n == 2) > allowed {
            break;
        }
        found = Some(begin);
    }
    found
}

/// Forms the coupling channel of the frame in `a`, its coordinates and phase flags, and its
/// own exponents; `stereo` for 2/0 mode, where phase flags can be sent.
pub(crate) fn form(a: &mut Analysis, stereo: bool) {
    let Analysis {
        coefficients,
        cpl: c,
        ..
    } = a;
    let range = c.range;
    let (list, n) = c.coupled();
    let coupled = list.get(..n).unwrap_or_default();
    c.phase_in_use = false;
    c.phase = [false; SUB_BANDS];
    let mut values = [[0f32; SUB_BANDS]; MAX_FULL];
    for (band, bins) in range.bands().enumerate() {
        let sums = Sums::new(coefficients, coupled, bins);
        let signs = sums.signs();
        if stereo && signs[1] < 0.0 {
            c.phase_in_use = true;
            if let Some(flag) = c.phase.get_mut(band) {
                *flag = true;
            }
        }
        let cpl = sums.power(&signs);
        for (i, &ch) in coupled.iter().enumerate() {
            let own = sums.product(i, i);
            let value = if own <= 0.0 {
                0.0
            } else if cpl <= 0.0 {
                f32::MAX
            } else {
                (own / cpl).sqrt()
            };
            if let Some(slot) = values.get_mut(ch).and_then(|v| v.get_mut(band)) {
                *slot = value;
            }
        }
        mix(coefficients, coupled, &signs, bins, &mut c.coefficients);
    }
    for &ch in coupled {
        let bands = range.band_count();
        if let (Some(slot), Some(v)) = (c.coordinates.get_mut(ch), values.get(ch)) {
            *slot = quantize(v, bands);
        }
    }
    let (start, end) = (range.start_bin(), range.end_bin());
    for (raw, block) in c.raw.iter_mut().zip(&c.coefficients) {
        raw.fill(0);
        let to = raw.get_mut(1..1 + end - start).unwrap_or_default();
        extract(block.get(start..end).unwrap_or_default(), to);
    }
}

/// Writes the coupling channel's bins `lo` to `hi` in every block into `out`: the average of
/// the coupled channels, each with its sign.
fn mix(
    coefficients: &[[[f32; BINS]; BLOCKS]],
    coupled: &[usize],
    signs: &[f32; MAX_FULL],
    (lo, hi): (usize, usize),
    out: &mut [[f32; BINS]; BLOCKS],
) {
    let share = 1.0 / coupled.len().max(1) as f32;
    for (block, slots) in out.iter_mut().enumerate() {
        let Some(slots) = slots.get_mut(lo..hi) else {
            continue;
        };
        slots.fill(0.0);
        for (&ch, &sign) in coupled.iter().zip(signs) {
            let bins = coefficients.get(ch).and_then(|c| c.get(block));
            let bins = bins.and_then(|b| b.get(lo..hi)).unwrap_or_default();
            for (slot, &v) in slots.iter_mut().zip(bins) {
                *slot += sign * share * v;
            }
        }
    }
}

/// Plans the coupling channel's exponents as `choice` allows, and puts them back at their own
/// bins.
pub(crate) fn plan(c: &mut Coupling, choice: Choice) {
    let (start, end) = (c.range.start_bin(), c.range.end_bin());
    strategy::plan_as(&c.raw, 1 + end - start, Role::Coupling, choice, &mut c.plan);
    for (to, from) in c.exponents.iter_mut().zip(&c.plan.exponents) {
        let bins = from.get(1..1 + end - start).unwrap_or_default();
        if let Some(slot) = to.get_mut(start..end) {
            slot.copy_from_slice(bins);
        }
    }
}

#[cfg(test)]
mod tests;
