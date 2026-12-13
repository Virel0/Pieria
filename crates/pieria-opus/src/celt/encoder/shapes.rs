//! Coding the bands' shapes (RFC 6716, 4.3.4), the encoder's side of the decoder's
//! `celt::bands`: each band split into halves or into mid and side while it has bits to
//! spare, each part searched for its nearest PVQ codeword (`alg_quant`). The bits are counted
//! exactly as the decoder counts them, so both split the same way; the encoder needn't rebuild
//! the bands it codes, as the reference's doesn't, so folding and noise are the decoder's alone.

use super::energy::Energies;
use crate::celt::BANDS;
use crate::celt::alloc::{
    Allocation, bits_to_pulses, cache_max, pulses, pulses_to_bits, start_bin,
};
use crate::celt::band::{deinterleave, haar};
use crate::celt::pvq::{rotate, sizes};
use crate::celt::split::{bitexact_cos, bitexact_log2tan, compute_qn, frac_mul16};
use crate::celt::tables::LOG_N;
use crate::range::BITRES;
use crate::range::encoder::Encoder;

/// What the bands' coding works from.
pub(super) struct Shapes<'a> {
    pub end: usize,
    pub alloc: &'a Allocation,
    pub tf_res: &'a [i32; BANDS],
    pub short_blocks: bool,
    pub spread: u32,
    /// The frame's bits, in eighths, less any reserved for anti-collapse.
    pub total_bits: i32,
    pub lm: usize,
    /// The bands' amplitudes, which intensity stereo mixes the channels by.
    pub amps: &'a Energies,
}

/// What every part of one band's coding shares.
struct Band<'e> {
    enc: &'e mut Encoder,
    band: usize,
    intensity: usize,
    spread: u32,
    tf_change: i32,
    remaining: i32,
    /// The band's amplitudes in each channel.
    amps: (f32, f32),
}

/// Codes every band's shape from the normalized spectra `x` and `y` (`quant_all_bands`).
pub(super) fn shapes(enc: &mut Encoder, s: &Shapes<'_>, x: &mut [f32], mut y: Option<&mut [f32]>) {
    let m = 1usize << s.lm;
    let bin = |band: usize| m * usize::try_from(start_bin(band)).unwrap_or(0);
    let blocks = if s.short_blocks { m } else { 1 };
    let mut balance = s.alloc.balance;
    let mut dual_stereo = s.alloc.dual_stereo;
    let coded = s.alloc.coded;
    for i in 0..s.end.min(BANDS) {
        let tell = enc.tell_frac();
        if i != 0 {
            balance -= tell;
        }
        let remaining = s.total_bits - tell - 1;
        let pulses = s.alloc.pulses.get(i).copied().unwrap_or(0);
        let b = if i < coded {
            let curr_balance = balance / 3.min((coded - i) as i32);
            (remaining + 1).min(pulses + curr_balance).clamp(0, 16383)
        } else {
            0
        };
        let at = |e: &[f32; BANDS]| e.get(i).copied().unwrap_or(0.0);
        let mut band = Band {
            enc: &mut *enc,
            band: i,
            intensity: s.alloc.intensity,
            spread: s.spread,
            tf_change: s.tf_res.get(i).copied().unwrap_or(0),
            remaining,
            amps: (at(&s.amps[0]), at(&s.amps[1])),
        };
        if dual_stereo && i == s.alloc.intensity {
            dual_stereo = false;
        }
        let range = bin(i)..bin(i + 1);
        let xb = x.get_mut(range.clone()).unwrap_or_default();
        let yb = y.as_deref_mut().and_then(|y| y.get_mut(range));
        match yb {
            Some(yb) if dual_stereo => {
                band.quant(xb, None, b / 2, blocks, s.lm as i32, 0);
                band.quant(yb, None, b / 2, blocks, s.lm as i32, 0);
            }
            yb => band.quant(xb, yb, b, blocks, s.lm as i32, 0),
        }
        balance += pulses + tell;
    }
}

/// The angle between the energies of `x` and `y`, or of their sum and difference for stereo,
/// in units of a quarter turn over 16384 (`stereo_itheta`).
fn itheta(x: &[f32], y: &[f32], stereo: bool) -> i32 {
    let (mut e_mid, mut e_side) = (1e-15f32, 1e-15f32);
    for (&a, &b) in x.iter().zip(y) {
        let (m, s) = if stereo { (a + b, a - b) } else { (a, b) };
        e_mid += m * m;
        e_side += s * s;
    }
    let angle = e_side.sqrt().atan2(e_mid.sqrt());
    (0.5 + 16384.0 * std::f32::consts::FRAC_2_PI * angle).floor() as i32
}

/// Mixes the channels into `x` by their amplitudes, for a band coded with intensity stereo.
fn intensity_stereo(x: &mut [f32], y: &[f32], (left, right): (f32, f32)) {
    let norm = 1e-15 + (1e-15 + left * left + right * right).sqrt();
    let (a1, a2) = (left / norm, right / norm);
    for (a, &b) in x.iter_mut().zip(y) {
        *a = a1 * *a + a2 * b;
    }
}

/// Turns left and right into mid and side.
fn stereo_split(x: &mut [f32], y: &mut [f32]) {
    const S: f32 = std::f32::consts::FRAC_1_SQRT_2;
    for (a, b) in x.iter_mut().zip(y.iter_mut()) {
        let (l, r) = (S * *a, S * *b);
        *a = l + r;
        *b = r - l;
    }
}

impl Band<'_> {
    /// Codes one part of a band (`quant_band`): `x`, and `y` for a stereo pair, with `b` bits
    /// over `blocks` blocks at `lm`, `level` splits deep.
    fn quant(
        &mut self,
        x: &mut [f32],
        y: Option<&mut [f32]>,
        b: i32,
        blocks: usize,
        lm: i32,
        level: u32,
    ) {
        let n = x.len();
        if n == 1 {
            // Just a sign per channel.
            for v in std::iter::once(x).chain(y) {
                if self.remaining >= 1 << BITRES {
                    self.enc
                        .bits(u32::from(v.first().is_some_and(|&s| s < 0.0)), 1);
                    self.remaining -= 1 << BITRES;
                }
            }
            return;
        }
        let stereo = y.is_some();
        let long_blocks = blocks == 1;
        let mut blocks = blocks;
        let mut b0 = blocks;
        if !stereo && level == 0 {
            let mut n_b = n / blocks.max(1);
            let mut tf_change = self.tf_change;
            let recombine = tf_change.max(0) as usize;
            for k in 0..recombine {
                haar(x, n >> k, 1 << k);
            }
            blocks >>= recombine;
            n_b <<= recombine;
            while n_b & 1 == 0 && tf_change < 0 {
                haar(x, n_b, blocks);
                blocks <<= 1;
                n_b >>= 1;
                tf_change += 1;
            }
            b0 = blocks;
            if b0 > 1 {
                deinterleave(x, n_b >> recombine, b0 << recombine, long_blocks);
            }
        }
        let split_mono = !stereo && lm != -1 && b > cache_max(self.band, lm) + 12 && n > 2;
        if stereo || split_mono {
            self.split(x, y, b, (blocks, b0), lm, level);
        } else {
            self.leaf(x, b, blocks, lm);
        }
    }

    /// Codes a part as one codeword, if its bits buy any pulses.
    fn leaf(&mut self, x: &mut [f32], b: i32, blocks: usize, lm: i32) {
        let mut q = bits_to_pulses(self.band, lm, b);
        let mut curr = pulses_to_bits(self.band, lm, q);
        self.remaining -= curr;
        while self.remaining < 0 && q > 0 {
            self.remaining += curr;
            q -= 1;
            curr = pulses_to_bits(self.band, lm, q);
            self.remaining -= curr;
        }
        if q != 0 {
            let k = usize::try_from(pulses(q)).unwrap_or(0);
            alg_quant(self.enc, x, k, self.spread, blocks);
        }
    }

    /// Codes the split angle (4.3.4.4) between `x` and `y`, mixing a stereo pair into mid and
    /// side (or into one channel for intensity stereo), and gives the angle, whether the side
    /// was inverted, and the bits it took.
    fn angle(
        &mut self,
        x: &mut [f32],
        y: &mut [f32],
        b: i32,
        b0: usize,
        lm: i32,
        stereo: bool,
    ) -> (i32, i32) {
        let n = x.len() as i32;
        let pulse_cap = i32::from(LOG_N.get(self.band).copied().unwrap_or(0)) + lm * (1 << BITRES);
        let offset = (pulse_cap >> 1) - if stereo && n == 2 { 16 } else { 4 };
        let mut qn = compute_qn(n, b, offset, pulse_cap, stereo);
        if stereo && self.band >= self.intensity {
            qn = 1;
        }
        let mut theta = itheta(x, y, stereo);
        let tell = self.enc.tell_frac();
        if qn != 1 {
            theta = (theta * qn + 8192) >> 14;
            if stereo && n > 2 {
                let (p0, x0) = (3, qn / 2);
                let ft = (p0 * (x0 + 1) + x0) as u32;
                let (fl, fh) = if theta <= x0 {
                    (p0 * theta, p0 * (theta + 1))
                } else {
                    (
                        (theta - 1 - x0) + (x0 + 1) * p0,
                        (theta - x0) + (x0 + 1) * p0,
                    )
                };
                self.enc.encode(fl as u32, fh as u32, ft);
            } else if b0 > 1 || stereo {
                self.enc.uint(theta as u32, qn as u32 + 1);
            } else {
                let half = qn >> 1;
                let ft = (half + 1) * (half + 1);
                let (fs, fl) = if theta <= half {
                    (theta + 1, (theta * (theta + 1)) >> 1)
                } else {
                    (
                        qn + 1 - theta,
                        ft - (((qn + 1 - theta) * (qn + 2 - theta)) >> 1),
                    )
                };
                self.enc.encode(fl as u32, (fl + fs) as u32, ft as u32);
            }
            theta = theta * 16384 / qn;
            if stereo {
                if theta == 0 {
                    intensity_stereo(x, y, self.amps);
                } else {
                    stereo_split(x, y);
                }
            }
        } else if stereo {
            let mut inv = theta > 8192;
            if inv {
                y.iter_mut().for_each(|v| *v = -*v);
            }
            intensity_stereo(x, y, self.amps);
            inv &= b > 2 << BITRES && self.remaining > 2 << BITRES;
            if b > 2 << BITRES && self.remaining > 2 << BITRES {
                self.enc.bit_logp(inv, 2);
            }
            theta = 0;
        }
        (theta, self.enc.tell_frac() - tell)
    }

    /// Codes a part split in two: a mono band in halves, or a stereo pair in mid and side.
    fn split(
        &mut self,
        x: &mut [f32],
        y: Option<&mut [f32]>,
        b: i32,
        (mut blocks, b0): (usize, usize),
        mut lm: i32,
        level: u32,
    ) {
        let stereo = y.is_some();
        let (x, y): (&mut [f32], &mut [f32]) = match y {
            Some(y) => (x, y),
            None => {
                let half = x.len() >> 1;
                lm -= 1;
                blocks = (blocks + 1) >> 1;
                x.split_at_mut(half)
            }
        };
        let n = x.len() as i32;
        let (theta, qalloc) = self.angle(x, y, b, b0, lm, stereo);
        let b = b - qalloc;
        let delta = match theta {
            0 => -16384,
            16384 => 16384,
            _ => frac_mul16(
                (n - 1) << 7,
                bitexact_log2tan(bitexact_cos(16384 - theta), bitexact_cos(theta)),
            ),
        };
        if n == 2 && stereo {
            let sbits = if theta != 0 && theta != 16384 {
                1 << BITRES
            } else {
                0
            };
            self.remaining -= qalloc + sbits;
            let (x2, y2) = if theta > 8192 { (y, x) } else { (x, y) };
            if sbits != 0
                && let ([a, b, ..], [c, d, ..]) = (&*x2, &*y2)
            {
                self.enc.bits(u32::from(a * d - b * c < 0.0), 1);
            }
            self.quant(x2, None, b - sbits, blocks, lm, level);
            return;
        }
        let mut delta = delta;
        if b0 > 1 && !stereo && theta & 0x3fff != 0 {
            if theta > 8192 {
                delta -= delta >> (4 - lm);
            } else {
                delta = (delta + ((n << BITRES) >> (5 - lm))).min(0);
            }
        }
        let mut mbits = b.min((b - delta) / 2).max(0);
        let mut sbits = b - mbits;
        self.remaining -= qalloc;
        let next = if stereo { 0 } else { level + 1 };
        let rebalance = self.remaining;
        if mbits >= sbits {
            self.quant(x, None, mbits, blocks, lm, next);
            let rebalance = mbits - (rebalance - self.remaining);
            if rebalance > 3 << BITRES && theta != 0 {
                sbits += rebalance - (3 << BITRES);
            }
            self.quant(y, None, sbits, blocks, lm, next);
        } else {
            self.quant(y, None, sbits, blocks, lm, next);
            let rebalance = sbits - (rebalance - self.remaining);
            if rebalance > 3 << BITRES && theta != 16384 {
                mbits += rebalance - (3 << BITRES);
            }
            self.quant(x, None, mbits, blocks, lm, next);
        }
    }
}

/// Codes `x`'s nearest codeword of `k` pulses (4.3.4.2), after the spreading rotation
/// (`alg_quant`): a projection onto the pyramid places most pulses, then each pulse left goes
/// where it most raises the correlation over the norm.
fn alg_quant(enc: &mut Encoder, x: &mut [f32], k: usize, spread: u32, blocks: usize) {
    let n = x.len();
    let mut iy = [0i32; 176];
    let Some(iy) = iy.get_mut(..n) else {
        return;
    };
    rotate(x, 1, blocks, k, spread);
    let mut negative = [false; 176];
    for (v, s) in x.iter_mut().zip(negative.iter_mut()) {
        if *v <= 0.0 {
            *s = true;
            *v = -*v;
        }
    }
    let mut y = [0f32; 176];
    let (mut xy, mut yy) = (0f32, 0f32);
    let mut left = k as i32;
    if k > n >> 1 {
        let mut sum: f32 = x.iter().sum();
        if !(sum > 1e-15 && sum < 64.0) {
            x.fill(0.0);
            if let Some(v) = x.first_mut() {
                *v = 1.0;
            }
            sum = 1.0;
        }
        let rcp = (k as f32 - 1.0) * (1.0 / sum);
        for ((p, yv), &v) in iy.iter_mut().zip(y.iter_mut()).zip(x.iter()) {
            *p = (rcp * v).floor() as i32;
            *yv = *p as f32;
            yy += *yv * *yv;
            xy += v * *yv;
            *yv *= 2.0;
            left -= *p;
        }
    }
    if left > n as i32 + 3
        && let Some(p) = iy.first_mut()
    {
        let tmp = left as f32;
        yy += tmp * tmp + tmp * y.first().copied().unwrap_or(0.0);
        *p += left;
        left = 0;
    }
    for _ in 0..left.max(0) {
        yy += 1.0;
        let best = best_pulse(x, y.get(..n).unwrap_or_default(), xy, yy);
        xy += x.get(best).copied().unwrap_or(0.0);
        if let (Some(yv), Some(p)) = (y.get_mut(best), iy.get_mut(best)) {
            yy += *yv;
            *yv += 2.0;
            *p += 1;
        }
    }
    for (p, &s) in iy.iter_mut().zip(negative.iter()) {
        if s {
            *p = -*p;
        }
    }
    if let Some(total) = crate::celt::pvq::codewords(n, k) {
        enc.uint(index(iy), total);
    }
}

/// Where one more pulse most raises the correlation `xy` over the norm `yy` (the norm's
/// own increase of 1 already in), with `y` holding twice the pulses so far: the first such place.
/// Eight places are scored side by side, each lane keeping its first best, so that it vectorizes;
/// the lanes' bests are then compared in order of place.
#[expect(
    clippy::indexing_slicing,
    reason = "lanes run below 8, the arrays' size and the chunks'"
)]
fn best_pulse(x: &[f32], y: &[f32], xy: f32, yy: f32) -> usize {
    let mut num = [-1e15f32; 8];
    let mut den = [0f32; 8];
    let mut at = [0usize; 8];
    let (cx, tx) = x.as_chunks::<8>();
    let (cy, ty) = y.as_chunks::<8>();
    for (c, (xs, ys)) in cx.iter().zip(cy).enumerate() {
        for l in 0..8 {
            let rxy = xy + xs[l];
            let ryy = yy + ys[l];
            let rxy = rxy * rxy;
            let better = den[l] * rxy > ryy * num[l];
            num[l] = if better { rxy } else { num[l] };
            den[l] = if better { ryy } else { den[l] };
            at[l] = if better { 8 * c + l } else { at[l] };
        }
    }
    // The lanes' bests and the tail's places, each taken over the best so far if it scores
    // higher, or as high from an earlier place.
    let (mut best, mut best_num, mut best_den) = (usize::MAX, -1e15f32, 0f32);
    let mut consider = |j: usize, rxy: f32, ryy: f32| {
        let (more, less) = (
            best_den * rxy > ryy * best_num,
            ryy * best_num > best_den * rxy,
        );
        if best == usize::MAX || more || (!less && j < best) {
            (best, best_num, best_den) = (j, rxy, ryy);
        }
    };
    if !cx.is_empty() {
        for l in 0..8 {
            consider(at[l], num[l], den[l]);
        }
    }
    let base = cx.len() * 8;
    for (j, (&v, &w)) in tx.iter().zip(ty).enumerate() {
        consider(base + j, (xy + v) * (xy + v), yy + w);
    }
    best.min(x.len().saturating_sub(1))
}

/// The index of the codeword `y` (4.3.4.2): the inverse of the decoder's walk, adding for each
/// dimension the codewords that come before its sign and magnitude with the pulses left.
fn index(y: &[i32]) -> u32 {
    let n = y.len();
    let mut k = y.iter().map(|v| v.unsigned_abs() as usize).sum::<usize>();
    let mut i = 0u64;
    for (j, &val) in y.iter().enumerate() {
        // With no pulses left, every dimension after adds nothing.
        if k == 0 {
            break;
        }
        let rest = n - j - 1;
        let (row, next) = (sizes(rest), sizes(rest + 1));
        let at = |r: &[u32], k: usize| u64::from(r.get(k).copied().unwrap_or(u32::MAX));
        let here = at(row, k);
        let half = (here + at(next, k)) >> 1;
        if val < 0 {
            i += half;
        }
        let mag = val.unsigned_abs() as usize;
        let walked: u64 = row
            .get(k - mag..k)
            .unwrap_or_default()
            .iter()
            .map(|&s| u64::from(s))
            .sum();
        i += half - here - walked;
        k -= mag;
    }
    i as u32
}

#[cfg(test)]
mod tests;
