//! One band's shape (RFC 6716, 4.3.4): split into halves or into mid and side while there are
//! bits to spare, each part a PVQ codeword or, without pulses, folded from the bands below or
//! filled with noise; with the time-frequency changes and stereo around it.

use super::alloc::{bits_to_pulses, cache_max, pulses, pulses_to_bits};
use super::pvq::{self, Scratch};
use crate::range::{BITRES, RangeDecoder};

/// The most bins one band has: the widest band at the longest transform.
pub(super) const MAX_BAND: usize = 176;

/// Hadamard orders of 2, 4, 8 and 16 blocks, each in turn.
const ORDERY: [usize; 30] = [
    1, 0, 3, 0, 2, 1, 7, 0, 4, 3, 6, 1, 5, 2, 15, 0, 8, 7, 12, 3, 11, 4, 14, 1, 9, 6, 13, 2, 10, 5,
];
const BIT_INTERLEAVE: [u32; 16] = [0, 1, 1, 1, 2, 3, 3, 3, 2, 3, 3, 3, 2, 3, 3, 3];
const BIT_DEINTERLEAVE: [u32; 16] = [
    0x00, 0x03, 0x0C, 0x0F, 0x30, 0x33, 0x3C, 0x3F, 0xC0, 0xC3, 0xCC, 0xCF, 0xF0, 0xF3, 0xFC, 0xFF,
];
/// Shapes of a band with no pulses whose folding source is spread this aggressively are filled
/// with noise instead.
pub(super) const SPREAD_AGGRESSIVE: u32 = 3;

/// The next value of CELT's linear congruential generator.
pub(super) fn lcg(seed: u32) -> u32 {
    seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)
}

/// What every part of one band's decoding shares.
pub(super) struct Band<'r, 'a> {
    pub rd: &'r mut RangeDecoder<'a>,
    pub band: usize,
    pub intensity: usize,
    pub spread: u32,
    pub tf_change: i32,
    pub remaining: i32,
    pub seed: u32,
    pub scratch: &'r mut Scratch,
    /// Whether the output is mono, so stereo bands are mixed down.
    pub mono_output: bool,
}

/// What one call decodes into: the shape of `x` (and of `y` for stereo), and where its folding
/// source and output go.
pub(super) struct Part<'s> {
    pub x: &'s mut [f32],
    pub y: Option<&'s mut [f32]>,
    pub b: i32,
    pub blocks: usize,
    pub lowband: Option<&'s mut [f32]>,
    pub lm: i32,
    pub lowband_out: Option<&'s mut [f32]>,
    pub level: u32,
    pub gain: f32,
    pub fill: u32,
}

/// The two-point Haar transform of pairs of `stride`-interleaved blocks.
pub(super) fn haar(x: &mut [f32], n0: usize, stride: usize) {
    const S: f32 = std::f32::consts::FRAC_1_SQRT_2;
    for i in 0..stride {
        for j in 0..n0 >> 1 {
            let (a, b) = (stride * 2 * j + i, stride * (2 * j + 1) + i);
            if let (Some(&t1), Some(&t2)) = (x.get(a), x.get(b)) {
                let (t1, t2) = (S * t1, S * t2);
                if let Some(v) = x.get_mut(a) {
                    *v = t1 + t2;
                }
                if let Some(v) = x.get_mut(b) {
                    *v = t1 - t2;
                }
            }
        }
    }
}

/// Puts `stride` interleaved blocks of `n0` one after another, in Hadamard order if `hadamard`.
pub(super) fn deinterleave(x: &mut [f32], n0: usize, stride: usize, hadamard: bool) {
    let mut tmp = [0f32; MAX_BAND];
    let order = ORDERY.get(stride.saturating_sub(2)..).unwrap_or_default();
    for i in 0..stride {
        let row = if hadamard {
            order.get(i).copied().unwrap_or(i)
        } else {
            i
        };
        for j in 0..n0 {
            if let (Some(t), Some(&v)) = (tmp.get_mut(row * n0 + j), x.get(j * stride + i)) {
                *t = v;
            }
        }
    }
    let n = (n0 * stride).min(x.len());
    x.get_mut(..n)
        .unwrap_or_default()
        .copy_from_slice(tmp.get(..n).unwrap_or_default());
}

/// Undoes [`deinterleave`].
fn interleave(x: &mut [f32], n0: usize, stride: usize, hadamard: bool) {
    let mut tmp = [0f32; MAX_BAND];
    let order = ORDERY.get(stride.saturating_sub(2)..).unwrap_or_default();
    for i in 0..stride {
        let row = if hadamard {
            order.get(i).copied().unwrap_or(i)
        } else {
            i
        };
        for j in 0..n0 {
            if let (Some(t), Some(&v)) = (tmp.get_mut(j * stride + i), x.get(row * n0 + j)) {
                *t = v;
            }
        }
    }
    let n = (n0 * stride).min(x.len());
    x.get_mut(..n)
        .unwrap_or_default()
        .copy_from_slice(tmp.get(..n).unwrap_or_default());
}

impl Band<'_, '_> {
    /// Decodes one part of a band and gives its collapse mask: which blocks got energy
    /// (`quant_band`).
    pub(super) fn decode(&mut self, mut p: Part<'_>) -> u32 {
        let n = p.x.len();
        let stereo = p.y.is_some();
        if n == 1 {
            return self.one_sample(p);
        }
        let n0 = n;
        let long_blocks = p.blocks == 1;
        let mut n_b = n / p.blocks.max(1);
        let mut recombine = 0;
        let mut time_divide = 0;
        let mut tf_change = self.tf_change;
        if !stereo && p.level == 0 {
            if tf_change > 0 {
                recombine = tf_change as u32;
            }
            for k in 0..recombine {
                if let Some(low) = p.lowband.as_deref_mut() {
                    haar(low, n >> k, 1 << k);
                }
                let f = p.fill as usize;
                let table = |i: usize| BIT_INTERLEAVE.get(i & 0xf).copied().unwrap_or(0);
                p.fill = table(f) | table(f >> 4) << 2;
            }
            p.blocks >>= recombine;
            n_b <<= recombine;
            while n_b & 1 == 0 && tf_change < 0 {
                if let Some(low) = p.lowband.as_deref_mut() {
                    haar(low, n_b, p.blocks);
                }
                p.fill |= p.fill << p.blocks;
                p.blocks <<= 1;
                n_b >>= 1;
                time_divide += 1;
                tf_change += 1;
            }
            if p.blocks > 1
                && let Some(low) = p.lowband.as_deref_mut()
            {
                deinterleave(low, n_b >> recombine, p.blocks << recombine, long_blocks);
            }
        }
        let b0 = p.blocks;
        let n_b0 = n_b;
        let split_mono = !stereo && p.lm != -1 && p.b > cache_max(self.band, p.lm) + 12 && n > 2;
        let (mut cm, mid, inv) = if stereo || split_mono {
            self.split(&mut p, b0, split_mono)
        } else {
            (self.leaf(&mut p), 0.0, false)
        };
        if let Some(y) = p.y {
            if n != 2 {
                stereo_merge(p.x, y, mid);
            }
            if inv {
                y.iter_mut().for_each(|v| *v = -*v);
            }
        } else if p.level == 0 {
            if b0 > 1 {
                interleave(p.x, n_b >> recombine, b0 << recombine, long_blocks);
            }
            let mut blocks = b0;
            let mut n_b = n_b0;
            for _ in 0..time_divide {
                blocks >>= 1;
                n_b <<= 1;
                cm |= cm >> blocks;
                haar(p.x, n_b, blocks);
            }
            for k in 0..recombine {
                cm = BIT_DEINTERLEAVE.get(cm as usize).copied().unwrap_or(cm);
                haar(p.x, n0 >> k, 1 << k);
            }
            blocks <<= recombine;
            if let Some(out) = p.lowband_out {
                let scale = (n0 as f32).sqrt();
                for (o, &v) in out.iter_mut().zip(p.x.iter()) {
                    *o = scale * v;
                }
            }
            cm &= (1u32 << blocks.min(31)) - 1;
        }
        cm
    }

    /// A band of one bin: just a sign per channel.
    fn one_sample(&mut self, p: Part<'_>) -> u32 {
        let mut b = p.b;
        let mut sample = |v: &mut [f32], this: &mut Self| {
            let mut negative = false;
            if this.remaining >= 1 << BITRES {
                negative = this.rd.bits(1) == 1;
                this.remaining -= 1 << BITRES;
                b -= 1 << BITRES;
            }
            if let Some(v) = v.first_mut() {
                *v = if negative { -1.0 } else { 1.0 };
            }
        };
        sample(p.x, self);
        if let Some(y) = p.y {
            sample(y, self);
        }
        if let (Some(out), Some(&x)) = (p.lowband_out, p.x.first())
            && let Some(o) = out.first_mut()
        {
            *o = x;
        }
        1
    }

    /// A part coded as one codeword, or folded or filled with noise if it has no pulses.
    fn leaf(&mut self, p: &mut Part<'_>) -> u32 {
        let mut q = bits_to_pulses(self.band, p.lm, p.b);
        let mut curr = pulses_to_bits(self.band, p.lm, q);
        self.remaining -= curr;
        while self.remaining < 0 && q > 0 {
            self.remaining += curr;
            q -= 1;
            curr = pulses_to_bits(self.band, p.lm, q);
            self.remaining -= curr;
        }
        if q != 0 {
            let k = usize::try_from(pulses(q)).unwrap_or(0);
            return pvq::unquant(self.rd, p.x, k, self.spread, p.blocks, p.gain, self.scratch);
        }
        let mask = (1u32 << p.blocks.min(31)) - 1;
        let fill = p.fill & mask;
        if fill == 0 {
            p.x.fill(0.0);
            return 0;
        }
        let cm = match p.lowband.as_deref() {
            None => {
                for v in p.x.iter_mut() {
                    self.seed = lcg(self.seed);
                    *v = ((self.seed as i32) >> 20) as f32;
                }
                mask
            }
            Some(low) => {
                for (v, &l) in p.x.iter_mut().zip(low.iter()) {
                    self.seed = lcg(self.seed);
                    let tmp = if self.seed & 0x8000 != 0 {
                        1.0 / 256.0
                    } else {
                        -1.0 / 256.0
                    };
                    *v = l + tmp;
                }
                fill
            }
        };
        pvq::renormalise(p.x, p.gain);
        cm
    }
}

/// Turns a decoded mid and side back into left and right (`stereo_merge`).
pub(super) fn stereo_merge(x: &mut [f32], y: &mut [f32], mid: f32) {
    let mut xp = 0f32;
    let mut side = 0f32;
    for (&a, &b) in x.iter().zip(y.iter()) {
        xp += a * b;
        side += b * b;
    }
    xp *= mid;
    let el = mid * mid + side - 2.0 * xp;
    let er = mid * mid + side + 2.0 * xp;
    if er < 6e-4 || el < 6e-4 {
        y.copy_from_slice(x);
        return;
    }
    let lgain = 1.0 / el.sqrt();
    let rgain = 1.0 / er.sqrt();
    for (a, b) in x.iter_mut().zip(y.iter_mut()) {
        let l = mid * *a;
        let r = *b;
        *a = lgain * (l - r);
        *b = rgain * (l + r);
    }
}

#[cfg(test)]
mod tests;
