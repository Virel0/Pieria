//! One frame: from each channel's samples to the frame's bytes, following 7.2's steps.
//! Everything a frame needs comes from its own samples ([`SPAN`] per channel), so frames can be
//! encoded in any order and the bytes don't depend on which thread made them.

use pieria_core::Error;

use super::allocate::{self, CODES};
use super::exponents::extract;
use super::fill::Fill;
use super::mantissas::Mantissas;
use super::mdct::{Mdct, WINDOW};
use super::settings::{Kind, Settings};
use super::strategy::{self, Choice, Plan};
use super::syntax::{self, LFE_END, NARROWEST, Shape};
use super::transient::Detector;
use super::writer::{Counter, Sink, Writer};
use crate::allocation::{self, BINS, Curve, Delta, Params};
use crate::imdct::BLOCK;
use crate::tables::FAST_GAIN;

/// Blocks in a frame.
pub(crate) const BLOCKS: usize = 6;

/// Samples before a frame's first window that the transient detector's filter starts on.
pub(crate) const LOOKBACK: usize = 256;

/// Samples per channel one frame is encoded from: the look-back, then the six blocks' windows,
/// each 256 on from the one before.
pub(crate) const SPAN: usize = LOOKBACK + (BLOCKS + 1) * BLOCK;

/// Most channels a frame has.
pub(crate) const CHANNELS: usize = 6;

/// What a frame's analysis found, for the syntax to write.
#[derive(Debug, Clone)]
pub(crate) struct Analysis {
    /// Each channel's coefficients by block; the LFE channel last.
    pub(crate) coefficients: [[[f32; BINS]; BLOCKS]; CHANNELS],
    /// Each channel's exponent plan.
    pub(crate) plans: [Plan; CHANNELS],
    /// Each full-bandwidth channel's `blksw` and `dithflag` by block.
    pub(crate) blksw: [[bool; BLOCKS]; 5],
    pub(crate) dither: [[bool; BLOCKS]; 5],
    /// The rematrixing flags of each block, in 2/0 mode.
    pub(crate) rematrix: [[bool; 4]; BLOCKS],
    /// The full-bandwidth channels' end bin.
    pub(crate) end: usize,
    /// Each channel's exponents by block, as its coefficients have them.
    pub(crate) raw: [[[u8; BINS]; BLOCKS]; CHANNELS],
}

impl Default for Analysis {
    fn default() -> Self {
        Self {
            coefficients: [[[0.0; BINS]; BLOCKS]; CHANNELS],
            plans: std::array::from_fn(|_| Plan::default()),
            blksw: [[false; BLOCKS]; 5],
            dither: [[true; BLOCKS]; 5],
            rematrix: [[false; 4]; BLOCKS],
            end: NARROWEST,
            raw: [[[0; BINS]; BLOCKS]; CHANNELS],
        }
    }
}

/// Encodes frames for one stream's settings.
#[derive(Debug, Clone)]
pub(crate) struct FrameEncoder {
    settings: Settings,
    shape: Shape,
    params: Params,
    mdct: Mdct,
    detector: Detector,
    a: Box<Analysis>,
    /// Each block's channels' curves.
    curves: Vec<Vec<Curve>>,
    /// The full-bandwidth channels' end bin for the bit rate.
    end: usize,
    mantissas: Mantissas,
}

impl FrameEncoder {
    /// An encoder for `settings`, which have been checked.
    pub(crate) fn new(settings: Settings) -> Self {
        let shape = Shape::new(&settings);
        Self {
            params: Params::new(CODES, settings.fscod()),
            mdct: Mdct::new(),
            detector: Detector::new(settings.sample_rate),
            a: Box::default(),
            curves: vec![Vec::new(); BLOCKS],
            end: bandwidth(&settings, shape.full),
            mantissas: Mantissas::default(),
            settings,
            shape,
        }
    }

    /// Encodes frame `index` from `pcm`, each channel's [`SPAN`] samples one after another in
    /// the layout's order, into `out`'s allocation.
    pub(crate) fn encode(
        &mut self,
        pcm: &[f32],
        index: u64,
        out: Vec<u8>,
    ) -> Result<Vec<u8>, Error> {
        let words = self.settings.frame_words(index);
        let total = words * 16;
        self.transform(pcm, self.end);
        self.plan_exponents(Choice::Any);
        let mut fill = self.fill(total);
        if fill.is_none() {
            // Too few bits for the exponents chosen: the fewest exponents there can be, at
            // the narrowest bandwidth.
            self.transform(pcm, NARROWEST);
            self.plan_exponents(Choice::Cheapest);
            fill = self.fill(total);
        }
        let fill = fill.ok_or(Error::Invalid {
            at: index,
            what: "a frame the bit rate can't hold",
        })?;
        let mut w = Writer::reuse(out);
        let cx = syntax::Frame {
            settings: &self.settings,
            shape: &self.shape,
            a: &self.a,
            fill: &fill,
            index,
            words,
        };
        syntax::header(&mut w, &cx);
        for (b, curves) in self.curves.iter().enumerate() {
            syntax::block(&mut w, &cx, b);
            syntax::mantissas(&mut w, &cx, &self.params, curves, &mut self.mantissas, b);
        }
        Ok(syntax::finish(w, &cx))
    }

    /// Decides block switching, transforms the channels, rematrixes them and takes each
    /// coefficient's exponent, for full-bandwidth channels ending at `end`.
    fn transform(&mut self, pcm: &[f32], end: usize) {
        let shape = self.shape;
        let a = &mut *self.a;
        a.blksw = self.detector.run(pcm, shape.full);
        if let [left, right, ..] = &mut a.blksw
            && shape.acmod == 2
        {
            // Rematrixing adds the two channels' coefficients, so both switch together.
            for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                *l |= *r;
                *r = *l;
            }
        }
        let channels = pcm
            .as_chunks::<SPAN>()
            .0
            .iter()
            .take(shape.channels())
            .enumerate();
        for (ch, samples) in channels {
            let switch = a.blksw.get(ch).copied().unwrap_or([false; BLOCKS]);
            let Some(coefficients) = a.coefficients.get_mut(ch) else {
                continue;
            };
            let windows = samples.get(LOOKBACK..).unwrap_or_default().windows(WINDOW);
            let blocks = coefficients
                .iter_mut()
                .zip(windows.step_by(BLOCK))
                .zip(&switch);
            for ((c, window), &short) in blocks {
                if let Ok(window) = <&[f32; WINDOW]>::try_from(window) {
                    self.mdct.run(window, short, c);
                }
            }
        }
        for (dither, switch) in a.dither.iter_mut().zip(&a.blksw) {
            // 7.2.9: no dither in a block that switched, nor in the one after.
            let mut before = false;
            for (d, &s) in dither.iter_mut().zip(switch) {
                *d = !s && !before;
                before = s;
            }
        }
        if shape.acmod == 2 {
            super::rematrix::apply(a, end);
        }
        a.end = end;
        for (raw, coefficients) in a.raw.iter_mut().zip(&a.coefficients).take(shape.channels()) {
            for (r, c) in raw.iter_mut().zip(coefficients) {
                extract(c, r);
            }
        }
    }

    /// Plans each channel's exponents as `choice` allows, and works out the curves.
    fn plan_exponents(&mut self, choice: Choice) {
        let shape = self.shape;
        let a = &mut *self.a;
        let channels = a.raw.iter().zip(a.plans.iter_mut());
        for (ch, (raw, plan)) in channels.enumerate().take(shape.channels()) {
            let lfe = ch == shape.full;
            let end = if lfe { LFE_END } else { a.end };
            strategy::plan(raw, end, lfe, choice, plan);
        }
        self.make_curves();
    }

    /// Works out every channel's masking curve in every block.
    fn make_curves(&mut self) {
        let end = self.a.end;
        let shape = self.shape;
        for b in 0..BLOCKS {
            let (before, rest) = self.curves.split_at_mut(b);
            let (Some(block), previous) = (rest.first_mut(), before.last()) else {
                continue;
            };
            block.clear();
            for (ch, plan) in self.a.plans.iter().enumerate().take(shape.channels()) {
                // A block that reuses its channel's exponents has the block before's curve.
                let reused = plan.strategy.get(b) == Some(&0);
                if let Some(curve) = previous.and_then(|p| p.get(ch)).filter(|_| reused) {
                    block.push(curve.clone());
                    continue;
                }
                let lfe = ch == shape.full;
                let Some(exponents) = plan.exponents.get(b) else {
                    continue;
                };
                let channel = allocation::Channel {
                    exponents,
                    start: 0,
                    end: if lfe { LFE_END } else { end },
                    fast_gain: FAST_GAIN
                        .get(usize::from(allocate::FGAINCOD))
                        .copied()
                        .unwrap_or(0),
                    snr_offset: 0,
                    leak: None,
                    delta: &Delta::default(),
                };
                if let Ok(curve) = allocation::curve(&self.params, &channel) {
                    block.push(curve);
                }
            }
        }
    }

    /// The SNR offsets and skip fields that fill `total` bits without going over, or `None`
    /// if the side information alone doesn't fit.
    fn fill(&self, total: usize) -> Option<Fill> {
        let mut same = [false; BLOCKS];
        for (b, s) in same.iter_mut().enumerate().skip(1) {
            let plans = self.a.plans.iter().take(self.shape.channels());
            *s = plans
                .map(|p| p.strategy.get(b).copied())
                .all(|s| s == Some(0));
        }
        let side = |fill: &Fill| -> [usize; BLOCKS + 1] {
            let cx = syntax::Frame {
                settings: &self.settings,
                shape: &self.shape,
                a: &self.a,
                fill,
                index: 0,
                words: total / 16,
            };
            let mut c = Counter::default();
            syntax::header(&mut c, &cx);
            let mut bits = [c.bits(); BLOCKS + 1];
            for (b, slot) in bits.iter_mut().skip(1).enumerate() {
                let mut c = Counter::default();
                syntax::block(&mut c, &cx, b);
                *slot = c.bits();
            }
            bits
        };
        let mantissas = |v: u16| allocate::block_bits(&self.params, &self.curves, &same, v);
        super::fill::fill(self.settings.kind == Kind::Ac3, total, side, mantissas)
    }
}

/// The full-bandwidth channels' end bin for the settings' bit rate per channel: wider as each
/// channel gets more bits.
fn bandwidth(settings: &Settings, full: usize) -> usize {
    // Bit rate per channel (kbit/s) and the highest frequency kept (Hz).
    const CUTOFFS: [(u32, u32); 7] = [
        (0, 7000),
        (32, 9000),
        (48, 12_000),
        (64, 15_000),
        (80, 17_000),
        (96, 18_500),
        (128, 20_000),
    ];
    let per_channel = settings.bit_rate / 1000 / full.max(1) as u32;
    let cutoff = CUTOFFS
        .iter()
        .rev()
        .find(|(rate, _)| per_channel >= *rate)
        .map_or(7000, |&(_, hz)| hz);
    let bin = (u64::from(cutoff) * 512 / u64::from(settings.sample_rate.max(1))) as usize;
    let end = bin.clamp(NARROWEST, 253);
    NARROWEST + (end - NARROWEST) / 3 * 3
}

#[cfg(test)]
mod tests;
