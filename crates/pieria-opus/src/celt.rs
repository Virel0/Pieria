//! CELT, Opus's transform layer (RFC 6716, 4.3): one frame's header and band energies, the
//! allocation and the bands' shapes, then the inverse MDCT, the post-filter and the
//! de-emphasis into 48 kHz samples, with the overlap and history kept between frames.

mod alloc;
mod band;
mod bands;
#[allow(
    dead_code,
    reason = "the CELT frame encoder, which uses it, comes in a following change"
)]
pub(crate) mod encoder;
mod energy;
pub(crate) mod fft;
mod mdct;
pub(crate) mod pvq;

mod split;
mod synthesis;
mod tables;

use crate::range::{BITRES, RangeDecoder};
use alloc::{Request, caps, width};
use tables::{SPREAD_ICDF, TAPSET_ICDF, TF_SELECT, TRIM_ICDF};

/// Bands in the 48 kHz mode.
pub(crate) const BANDS: usize = 21;
/// Samples of overlap between frames.
pub(crate) const OVERLAP: usize = 120;
/// The most coded bins in a frame: the end of the last band at the longest transform.
pub(crate) const MAX_BINS: usize = 800;
/// The most samples a frame holds: 20 ms.
pub(crate) const MAX_FRAME: usize = 960;
/// The most fine energy bits a band takes.
pub(crate) const MAX_FINE_BITS: i32 = 8;
/// The history kept for each channel: the post-filter's longest period and the frame.
const HISTORY: usize = 2048;
/// The post-filter's longest period.
const MAX_PERIOD: usize = 1024;
/// The post-filter's shortest period.
const MIN_PERIOD: usize = 15;
/// Log2 energy below which a band is silent.
const SILENT: f32 = -28.0;

/// What one CELT frame's header says, before the bands.
pub(crate) struct Header {
    silence: bool,
    postfilter: (usize, f32, usize),
    transient: bool,
    intra: bool,
}

/// The CELT decoder's state between frames.
#[derive(Debug, Clone)]
pub(crate) struct CeltDecoder {
    /// Output channels: 1 or 2.
    channels: usize,
    /// Coded channels in the current frame.
    stream_channels: usize,
    /// The first and last coded bands; SILK covers those below `start` in hybrid frames.
    pub start: usize,
    pub end: usize,
    /// The final range of the last frame, which also seeds the noise of the next.
    pub rng: u32,
    loss_count: u32,
    postfilter: [(usize, f32, usize); 2],
    preemph: [f32; 2],
    /// For each channel, [`HISTORY`] samples of output before de-emphasis and the overlap.
    history: [Vec<f32>; 2],
    energy: [[f32; BANDS]; 2],
    log_e: [[f32; BANDS]; 2],
    log_e2: [[f32; BANDS]; 2],
    background: [[f32; BANDS]; 2],
    mdct: mdct::Mdct,
    x: Vec<f32>,
    freq: Vec<f32>,
    pvq: pvq::Scratch,
}

impl CeltDecoder {
    /// A decoder for `channels` output channels, 1 or 2.
    pub(crate) fn new(channels: usize) -> Self {
        let mut d = Self {
            channels,
            stream_channels: channels,
            start: 0,
            end: BANDS,
            rng: 0,
            loss_count: 0,
            postfilter: [(0, 0.0, 0); 2],
            preemph: [0.0; 2],
            history: [vec![0.0; HISTORY + OVERLAP], vec![0.0; HISTORY + OVERLAP]],
            energy: [[0.0; BANDS]; 2],
            log_e: [[SILENT; BANDS]; 2],
            log_e2: [[SILENT; BANDS]; 2],
            background: [[0.0; BANDS]; 2],
            mdct: mdct::Mdct::new(),
            x: vec![0.0; 2 * MAX_FRAME],
            freq: vec![0.0; 2 * MAX_FRAME],
            pvq: pvq::Scratch::default(),
        };
        d.reset();
        d
    }

    /// Forgets everything kept between frames (`OPUS_RESET_STATE`).
    pub(crate) fn reset(&mut self) {
        self.rng = 0;
        self.loss_count = 0;
        self.postfilter = [(0, 0.0, 0); 2];
        self.preemph = [0.0; 2];
        self.history.iter_mut().for_each(|h| h.fill(0.0));
        self.energy = [[0.0; BANDS]; 2];
        self.log_e = [[SILENT; BANDS]; 2];
        self.log_e2 = [[SILENT; BANDS]; 2];
        self.background = [[0.0; BANDS]; 2];
    }

    /// CELT's window: its rising half, over the overlap.
    pub(crate) fn window(&self) -> [f32; OVERLAP] {
        self.mdct.window
    }

    /// Whether this decoder runs the fused code where the processor has it (`crate::simd`).
    pub(crate) fn fused(&self) -> bool {
        self.pvq.fused
    }

    /// Makes this decoder run the twins of the fused code, for comparing the two.
    pub(crate) fn plain(&mut self) {
        self.pvq.fused = false;
    }

    /// Sets how many channels the next frames code.
    pub(crate) fn set_stream_channels(&mut self, channels: usize) {
        self.stream_channels = channels.clamp(1, 2);
    }

    /// Decodes a frame of `n` samples (120 to 960) from `rd`, whose whole storage is the
    /// frame, into `out`: each output channel's `n` samples, `stride` apart (`celt_decode`).
    /// A frame of one byte or less is concealed.
    pub(crate) fn decode(
        &mut self,
        rd: &mut RangeDecoder<'_>,
        n: usize,
        out: &mut [f32],
        stride: usize,
    ) {
        let lm = match n {
            120 => 0,
            240 => 1,
            480 => 2,
            _ => 3,
        };
        let n = 120 << lm;
        if rd.storage() <= 1 {
            self.conceal(n, lm, out, stride);
            return;
        }
        let c = self.stream_channels;
        if c == 1 {
            let [a, b] = &mut self.energy;
            a.iter_mut().zip(b.iter()).for_each(|(a, &b)| *a = a.max(b));
        }
        let total_bits = rd.storage() as i32 * 8;
        let header = self.header(rd, total_bits, lm);
        energy::coarse(
            rd,
            &mut self.energy,
            (self.start, self.end),
            header.intra,
            c,
            lm,
        );
        let tf_res = tf_decode(rd, (self.start, self.end), header.transient, lm);
        let spread = if rd.tell() + 4 <= total_bits {
            rd.icdf(&SPREAD_ICDF, 5) as u32
        } else {
            2
        };
        self.bands(rd, &header, (&tf_res, spread), total_bits, lm);
        self.synthesize(n, lm, &header, out, stride);
        self.rng = rd.range();
        self.loss_count = 0;
    }

    /// Reads the silence flag, the post-filter, the transient and intra flags (4.3.1, 4.3.7.1).
    fn header(&self, rd: &mut RangeDecoder<'_>, total_bits: i32, lm: usize) -> Header {
        let mut tell = rd.tell();
        let silence = if tell >= total_bits {
            true
        } else if tell == 1 {
            rd.bit_logp(15)
        } else {
            false
        };
        if silence {
            // Every remaining bit counts as read: the decoder reads zeros from here on.
            rd.skip_to_end();
            tell = total_bits;
        }
        let mut postfilter = (0, 0.0, 0);
        if self.start == 0 && tell + 16 <= total_bits {
            if rd.bit_logp(1) {
                let octave = rd.uint(6);
                let period = (16 << octave) + rd.bits(4 + octave) as usize - 1;
                let qg = rd.bits(3);
                let tapset = if rd.tell() + 2 <= total_bits {
                    rd.icdf(&TAPSET_ICDF, 2)
                } else {
                    0
                };
                postfilter = (period, 0.09375 * (qg + 1) as f32, tapset);
            }
            tell = rd.tell();
        }
        let transient = if lm > 0 && tell + 3 <= total_bits {
            let t = rd.bit_logp(3);
            tell = rd.tell();
            t
        } else {
            false
        };
        let intra = tell + 3 <= total_bits && rd.bit_logp(3);
        Header {
            silence,
            postfilter,
            transient,
            intra,
        }
    }

    /// Reads each band's boost (4.3.3, `dynalloc`) and gives the boosts and the bits left to
    /// share, both in eighths.
    fn boosts(
        &self,
        rd: &mut RangeDecoder<'_>,
        caps: &[i32; BANDS],
        mut total: i32,
        lm: usize,
    ) -> ([i32; BANDS], i32) {
        let c = self.stream_channels as i32;
        let mut offsets = [0; BANDS];
        let mut logp = 6;
        let mut tell = rd.tell_frac() as i32;
        let bands = offsets.iter_mut().zip(caps).enumerate();
        for (i, (offset, &cap)) in bands.take(self.end).skip(self.start) {
            let w = (c * width(i)) << lm;
            let quanta = (w << BITRES).min((6 << BITRES).max(w));
            let mut loop_logp = logp;
            let mut boost = 0;
            while tell + (loop_logp << BITRES) < total && boost < cap {
                let flag = rd.bit_logp(loop_logp as u32);
                tell = rd.tell_frac() as i32;
                if !flag {
                    break;
                }
                boost += quanta;
                total -= quanta;
                loop_logp = 1;
            }
            *offset = boost;
            if boost > 0 {
                logp = (logp - 1).max(2);
            }
        }
        (offsets, total)
    }

    /// Decodes the allocation, the fine energy and every band's shape into `self.x`, then the
    /// bits left and anti-collapse (4.3.3 to 4.3.5).
    fn bands(
        &mut self,
        rd: &mut RangeDecoder<'_>,
        header: &Header,
        (tf_res, spread): (&[i32; BANDS], u32),
        total_bits: i32,
        lm: usize,
    ) {
        let c = self.stream_channels;
        let range = (self.start, self.end);
        let caps = caps(lm, c);
        let (offsets, total) = self.boosts(rd, &caps, total_bits << BITRES, lm);
        let trim = if rd.tell_frac() as i32 + (6 << BITRES) <= total {
            rd.icdf(&TRIM_ICDF, 7) as i32
        } else {
            5
        };
        let mut bits = (total_bits << BITRES) - rd.tell_frac() as i32 - 1;
        let anti_collapse_rsv = if header.transient && lm >= 2 && bits >= (lm as i32 + 2) << BITRES
        {
            1 << BITRES
        } else {
            0
        };
        bits -= anti_collapse_rsv;
        let request = Request {
            start: self.start,
            end: self.end,
            offsets: &offsets,
            caps: &caps,
            trim,
            total: bits,
            channels: c,
            lm,
        };
        let alloc = alloc::compute(rd, &request);
        energy::fine(rd, &mut self.energy, range, &alloc.fine, c);
        let shapes = bands::Shapes {
            start: self.start,
            end: self.end,
            alloc: &alloc,
            tf_res,
            short_blocks: header.transient,
            spread,
            total_bits: (total_bits << BITRES) - anti_collapse_rsv,
            channels: c,
            lm,
            mono_output: self.channels == 1,
        };
        let n = 120 << lm;
        let mut masks = [[0u8; 2]; BANDS];
        self.x.fill(0.0);
        let (x, y) = self.x.split_at_mut(n);
        let y = if c == 2 { y.get_mut(..n) } else { None };
        bands::shapes(rd, &shapes, x, y, &mut masks, &mut self.rng, &mut self.pvq);
        let anti_collapse = anti_collapse_rsv > 0 && rd.bits(1) == 1;
        let left = total_bits - rd.tell();
        let (fine, priority) = (&alloc.fine, &alloc.priority);
        energy::finalise(rd, &mut self.energy, range, fine, priority, left, c);
        if anti_collapse {
            let history = bands::History {
                energy: &self.energy,
                prev1: &self.log_e,
                prev2: &self.log_e2,
            };
            let x = self.x.get_mut(..c * n).unwrap_or_default();
            bands::anti_collapse(x, c, &masks, &shapes, &history, self.rng);
        }
    }
}

/// Decodes each band's time-frequency change (4.3.4.5).
pub(super) fn tf_decode(
    rd: &mut RangeDecoder<'_>,
    range: (usize, usize),
    transient: bool,
    lm: usize,
) -> [i32; BANDS] {
    let mut tf_res = [0; BANDS];
    let mut budget = rd.storage() as u32 * 8;
    let mut tell = rd.tell() as u32;
    let mut logp = if transient { 2 } else { 4 };
    let select_rsv = lm > 0 && tell + logp < budget;
    budget -= u32::from(select_rsv);
    let mut changed = 0;
    let mut curr = 0;
    for res in tf_res.iter_mut().take(range.1).skip(range.0) {
        if tell + logp <= budget {
            curr ^= i32::from(rd.bit_logp(logp));
            tell = rd.tell() as u32;
            changed |= curr;
        }
        *res = curr;
        logp = if transient { 4 } else { 5 };
    }
    let row = TF_SELECT.get(lm).copied().unwrap_or_default();
    let t = 4 * usize::from(transient);
    let pick = |select: usize, flag: i32| {
        i32::from(
            row.get(t + 2 * select + flag as usize)
                .copied()
                .unwrap_or(0),
        )
    };
    let select = usize::from(select_rsv && pick(0, changed) != pick(1, changed) && rd.bit_logp(1));
    for res in tf_res.iter_mut().take(range.1).skip(range.0) {
        *res = pick(select, *res);
    }
    tf_res
}

#[cfg(test)]
mod tests;
