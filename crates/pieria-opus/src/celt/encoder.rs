//! The CELT encoder (RFC 6716, 5.3): one 20 ms frame of 48 kHz mono or stereo at a time, at a
//! variable bit rate around a target, as the reference's float encoder (`celt_encode_with_ec`)
//! codes it. The bitstream is the decoder's (`super::CeltDecoder`), so every frame decodes to
//! the same final range in both; what to code is decided as the reference's encoder decides it
//! (`docs/decisions/opus-encoder.md`). The pre-filter's and the silence's constants are copied
//! from its code; `LICENSE-RFC6716` holds the notice they came with.

use super::alloc::{self, Choices, Request, caps, width};
use super::synthesis::PREEMPHASIS;
use super::tables::{E_MEANS, SPREAD_ICDF, TAPSET_ICDF, TRIM_ICDF};
use super::{BANDS, MAX_PERIOD, MIN_PERIOD, OVERLAP};
use crate::range::encoder::Encoder;
use crate::range::{BITRES, ilog};
use analysis::{SPREAD_NORMAL, Spreading};
use energy::Energies;

mod analysis;
mod energy;
mod mdct;
mod pitch;
mod shapes;

/// Samples in a frame: 20 ms at 48 kHz.
pub(crate) const FRAME: usize = 960;
/// The frame's transform size: `120 << LM`.
const LM: usize = 3;
/// The most bytes a CELT frame takes, less the packet's table of contents.
pub(crate) const MAX_BYTES: usize = 1275;

/// Encodes one CELT stream of one or two channels.
#[derive(Debug, Clone)]
pub(crate) struct CeltEncoder {
    channels: usize,
    mdct: mdct::Forward,
    /// The pre-emphasis filter's memory, per channel.
    preemph: [f32; 2],
    /// The pre-filtered input's last `OVERLAP` samples, which start the next transform.
    in_mem: [[f32; OVERLAP]; 2],
    /// The pre-emphasized input's last `MAX_PERIOD` samples, which the pre-filter reaches back to.
    prefilter_mem: [Vec<f32>; 2],
    /// The pre-filter of the frame before: period, gain and tap set.
    prefilter: (usize, f32, usize),
    /// The energies as coded, the decoder's prediction for the next frame.
    old: Energies,
    spreading: Spreading,
    last_coded_bands: usize,
    consec_transient: u32,
    /// The variable bit rate's drift from its target and the offset that corrects it, in
    /// eighths of a bit, and how many frames it has seen.
    vbr: (i32, i32, i32),
    rng: u32,
    /// Buffers reused frame to frame.
    input: [Vec<f32>; 2],
    pre: [Vec<f32>; 2],
    freq: Vec<f32>,
    x: Vec<f32>,
}

/// What the frame's analysis decided, for the steps that code it.
struct Frame {
    silence: bool,
    transient: bool,
    /// The pre-filter's period, gain and tap set, and whether it is on.
    prefilter: (usize, f32, usize),
    pf_on: bool,
    amps: Energies,
    log_e: Energies,
}

/// The frame's size as it is worked out: in bytes it may take, bytes the analysis plans with,
/// and its bits.
struct Budget {
    compressed: usize,
    available: i32,
    effective: i32,
    total_bits: i32,
    vbr_rate: i32,
}

/// The allocation's choices as the encoder makes them: band skipping with hysteresis from the
/// frame before, and the intensity band and dual stereo its analysis chose.
struct Chosen<'e> {
    enc: &'e mut Encoder,
    prev: usize,
    intensity: usize,
    dual: bool,
}

impl Choices for Chosen<'_> {
    fn keep(&mut self, j: usize, band_bits: i32, width: i32, lm: usize) -> bool {
        let share = if j < self.prev { 7 } else { 9 };
        let keep = band_bits > ((share * width) << lm << BITRES) >> 4;
        self.enc.bit_logp(keep, 1);
        keep
    }

    fn intensity(&mut self, start: usize, coded: usize) -> usize {
        let intensity = self.intensity.min(coded);
        self.enc
            .uint((intensity - start) as u32, (coded + 1 - start) as u32);
        intensity
    }

    fn dual_stereo(&mut self) -> bool {
        self.enc.bit_logp(self.dual, 1);
        self.dual
    }
}

impl CeltEncoder {
    /// An encoder of `channels` channels, 1 or 2.
    pub(crate) fn new(channels: usize) -> Self {
        let channels = channels.clamp(1, 2);
        Self {
            channels,
            mdct: mdct::Forward::new(),
            preemph: [0.0; 2],
            in_mem: [[0.0; OVERLAP]; 2],
            prefilter_mem: [0, 1].map(|_| vec![0.0; MAX_PERIOD]),
            prefilter: (MIN_PERIOD, 0.0, 0),
            old: [[0.0; BANDS]; 2],
            spreading: Spreading {
                average: 256,
                hf_average: 0,
                tapset: 0,
                last: SPREAD_NORMAL,
            },
            last_coded_bands: 0,
            consec_transient: 0,
            vbr: (0, 0, 0),
            rng: 0,
            input: [0, 1].map(|_| vec![0.0; FRAME + OVERLAP]),
            pre: [0, 1].map(|_| vec![0.0; MAX_PERIOD + FRAME]),
            freq: vec![0.0; 2 * FRAME],
            x: vec![0.0; 2 * FRAME],
        }
    }

    /// The range coder's state after the last frame: what a decoder ends the frame on.
    pub(crate) fn final_range(&self) -> u32 {
        self.rng
    }

    /// Encodes one frame of `FRAME` interleaved samples per channel, full scale at 1, at a
    /// variable rate around `bitrate` bits a second, and gives the frame's bytes.
    pub(crate) fn encode(&mut self, pcm: &[f32], bitrate: i32) -> Vec<u8> {
        let c = self.channels;
        let mut enc = Encoder::new(MAX_BYTES);
        let vbr_rate = (bitrate.clamp(6_000, 510_000) * FRAME as i32 + 3_000) / 6_000;
        let mut budget = Budget {
            compressed: MAX_BYTES,
            available: MAX_BYTES as i32,
            effective: vbr_rate >> (3 + BITRES),
            total_bits: MAX_BYTES as i32 * 8,
            vbr_rate,
        };
        let silence = self.preemphasize(pcm);
        enc.bit_logp(silence, 15);
        if silence {
            budget.compressed = 2;
            budget.available = 2;
            budget.effective = 2;
            budget.total_bits = 16;
            enc.shrink(2);
            enc.fill_tell();
        }
        let (prefilter, pf_on) = self.prefilter(&mut enc, &budget, silence);
        let mut transient = false;
        if enc.tell() + 3 <= budget.total_bits {
            let input = [self.input[0].as_slice(), self.input[1].as_slice()];
            transient = analysis::transient(input, FRAME + OVERLAP, c);
            enc.bit_logp(transient, 3);
        }
        let (amps, log_e) = self.analyse(transient);
        let frame = Frame {
            silence,
            transient,
            prefilter,
            pf_on,
            amps,
            log_e,
        };
        self.code(&mut enc, &frame, &mut budget);
        self.finish(&frame);
        self.rng = enc.range();
        enc.done().0
    }

    /// Scales, pre-emphasizes and stores the frame's input after the overlap and pre-filter
    /// history, and gives whether it is all zeros (silence).
    #[expect(
        clippy::indexing_slicing,
        reason = "channels run below the encoder's, at most 2, and bands below BANDS: the arrays' sizes"
    )]
    fn preemphasize(&mut self, pcm: &[f32]) -> bool {
        let c = self.channels;
        let mut silence = true;
        for ch in 0..c {
            let (Some(input), Some(pre)) = (
                self.input[ch].get_mut(OVERLAP..),
                self.pre[ch].get_mut(MAX_PERIOD..),
            ) else {
                continue;
            };
            let samples = pcm
                .iter()
                .skip(ch)
                .step_by(c)
                .chain(std::iter::repeat(&0.0));
            for ((v, p), &s) in input.iter_mut().zip(pre.iter_mut()).zip(samples) {
                let x = if s.is_nan() {
                    0.0
                } else {
                    (s * 32768.0).clamp(-65536.0, 65536.0)
                };
                *v = x + self.preemph[ch];
                self.preemph[ch] = -PREEMPHASIS * x;
                silence &= *v == 0.0;
                *p = *v;
            }
            if let Some(history) = self.pre[ch].get_mut(..MAX_PERIOD) {
                history.copy_from_slice(&self.prefilter_mem[ch]);
            }
        }
        silence
    }

    /// Finds the pitch, codes the pre-filter's parameters and filters the input with it
    /// (4.3.7.1, the encoder's half); gives the filter and whether it is on.
    #[expect(
        clippy::indexing_slicing,
        reason = "channels run below the encoder's, at most 2, and bands below BANDS: the arrays' sizes"
    )]
    fn prefilter(
        &mut self,
        enc: &mut Encoder,
        budget: &Budget,
        silence: bool,
    ) -> ((usize, f32, usize), bool) {
        let c = self.channels;
        let (prev_period, prev_gain, prev_tapset) = self.prefilter;
        let (mut period, mut gain, mut tapset) = (MIN_PERIOD, 0.0, 0);
        if budget.available > 12 * c as i32 && !silence {
            let pre = [self.pre[0].as_slice(), self.pre[1].as_slice()];
            let lp = pitch::downsample(pre, c, MAX_PERIOD + FRAME);
            let found = pitch::search(
                lp.get(MAX_PERIOD >> 1..).unwrap_or_default(),
                &lp,
                FRAME,
                MAX_PERIOD - MIN_PERIOD,
            );
            period = MAX_PERIOD - found.min(MAX_PERIOD - MIN_PERIOD);
            gain = pitch::remove_doubling(&lp, FRAME, &mut period, (prev_period, prev_gain));
            period = period.min(MAX_PERIOD - 2);
            gain *= 0.7;
            tapset = self.spreading.tapset;
        }
        let mut threshold = 0.2f32;
        if period.abs_diff(prev_period) * 10 > period {
            threshold += 0.2;
        }
        if budget.available < 25 {
            threshold += 0.1;
        }
        if budget.available < 35 {
            threshold += 0.1;
        }
        if prev_gain > 0.4 {
            threshold -= 0.1;
        }
        if prev_gain > 0.55 {
            threshold -= 0.1;
        }
        let on = gain >= threshold.max(0.2);
        if on {
            if (gain - prev_gain).abs() < 0.1 {
                gain = prev_gain;
            }
            let qg = ((0.5 + gain * 32.0 / 3.0).floor() as i32 - 1).clamp(0, 7);
            enc.bit_logp(true, 1);
            let p = period as u32 + 1;
            let octave = ilog(p) - 5;
            enc.uint(octave, 6);
            enc.bits(p - (16 << octave), 4 + octave);
            enc.bits(qg as u32, 3);
            if enc.tell() + 2 <= budget.total_bits {
                enc.icdf(tapset, &TAPSET_ICDF, 2);
            } else {
                tapset = 0;
            }
            gain = 0.093_75 * (qg + 1) as f32;
        } else {
            // The flag's place counts from the frame's start: a silent frame has no room.
            if !silence && 17 <= budget.total_bits {
                enc.bit_logp(false, 1);
            }
            gain = 0.0;
        }
        let window = self.mdct.window;
        for ch in 0..c {
            let input = &mut self.input[ch];
            if let Some(head) = input.get_mut(..OVERLAP) {
                head.copy_from_slice(&self.in_mem[ch]);
            }
            let out = input.get_mut(OVERLAP..).unwrap_or_default();
            let t = (prev_period.max(MIN_PERIOD), period);
            pitch::comb(
                out,
                &self.pre[ch],
                t,
                (-prev_gain, -gain),
                (prev_tapset, tapset),
                &window,
            );
            if let Some(tail) = input.get(FRAME..FRAME + OVERLAP) {
                self.in_mem[ch].copy_from_slice(tail);
            }
            if let Some(last) = self.pre[ch].get(FRAME..FRAME + MAX_PERIOD) {
                self.prefilter_mem[ch].copy_from_slice(last);
            }
        }
        ((period, gain, tapset), on)
    }

    /// The transforms, the bands' amplitudes and log2 energies, and the normalized bands in
    /// `self.x`.
    #[expect(
        clippy::indexing_slicing,
        reason = "channels run below the encoder's, at most 2, and bands below BANDS: the arrays' sizes"
    )]
    fn analyse(&mut self, transient: bool) -> (Energies, Energies) {
        let c = self.channels;
        let m = 1usize << LM;
        for ch in 0..c {
            let input = self.input[ch].as_slice();
            let freq = self.freq.get_mut(ch * FRAME..).unwrap_or_default();
            if transient {
                let short = FRAME / m;
                for b in 0..m {
                    let block = input.get(b * short..).unwrap_or_default();
                    let out = freq.get_mut(b..).unwrap_or_default();
                    self.mdct.forward(block, out, 3, m);
                }
            } else {
                self.mdct.forward(input, freq, 0, 1);
            }
        }
        let mut amps = [[0f32; BANDS]; 2];
        let mut log_e = [[0f32; BANDS]; 2];
        for ch in 0..c {
            let freq = self
                .freq
                .get(ch * FRAME..(ch + 1) * FRAME)
                .unwrap_or_default();
            let x = self
                .x
                .get_mut(ch * FRAME..(ch + 1) * FRAME)
                .unwrap_or_default();
            for band in 0..BANDS {
                let bins = analysis_bins(band);
                let f = freq.get(bins.clone()).unwrap_or_default();
                let amp = (1e-27 + f.iter().map(|v| v * v).sum::<f32>()).sqrt();
                amps[ch][band] = amp;
                let log2 = (std::f64::consts::LOG2_E * f64::from(amp).ln()) as f32;
                log_e[ch][band] = log2 - E_MEANS.get(band).copied().unwrap_or(0.0);
                let g = 1.0 / (1e-27 + amp);
                for (o, &v) in x.get_mut(bins).unwrap_or_default().iter_mut().zip(f) {
                    *o = v * g;
                }
            }
        }
        (amps, log_e)
    }
}

/// The bins of band `band` at the frame's size.
fn analysis_bins(band: usize) -> std::ops::Range<usize> {
    let at = |b: usize| usize::try_from(alloc::start_bin(b)).unwrap_or(0) << LM;
    at(band)..at(band + 1)
}

mod code;

#[cfg(test)]
mod tests;
