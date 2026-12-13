//! Coding the band energies (RFC 6716, 4.3.2), as the decoder's `celt::energy` reads them: the
//! coarse energy against the prediction from the frame before and the band below, tried both
//! with and without the frame before and kept the cheaper way (`quant_coarse_energy`); the
//! fine energy in raw bits; and the bits left at the end.

use crate::celt::tables::{BETA_COEF, BETA_INTRA, E_PROB_MODEL, PRED_COEF, SMALL_ENERGY_ICDF};
use crate::celt::{BANDS, MAX_FINE_BITS};
use crate::range::encoder::Encoder;

/// Energies for each channel and band, in log2 units.
pub(super) type Energies = [[f32; BANDS]; 2];

/// Codes `value` with the Laplace-like model whose probability of 0 is `fs` and whose tail
/// decays by `decay`, both out of 32768; a value past the model's tail is clamped to its last
/// (`ec_laplace_encode`, the inverse of 4.3.2.1's decoding).
fn laplace(enc: &mut Encoder, value: &mut i32, fs: u32, decay: u32) {
    // The least probability any value has, and how many values each side always keep it.
    const MINP: i32 = 1;
    const NMIN: i32 = 16;
    let (mut fl, mut fs, decay) = (0i32, fs as i32, decay as i32);
    if *value != 0 {
        let s = -i32::from(*value < 0);
        let val = (*value + s) ^ s;
        fl = fs;
        fs = ((32768 - MINP * (2 * NMIN) - fs) * (16384 - decay)) >> 15;
        let mut i = 1;
        while fs > 0 && i < val {
            fs *= 2;
            fl += fs + 2 * MINP;
            fs = (fs * decay) >> 15;
            i += 1;
        }
        if fs == 0 {
            let ndi_max = ((32768 - fl + MINP - 1) - s) >> 1;
            let di = (val - i).min(ndi_max - 1);
            fl += (2 * di + 1 + s) * MINP;
            fs = MINP.min(32768 - fl);
            *value = (i + di + s) ^ s;
        } else {
            fs += MINP;
            fl += fs & !s;
        }
    }
    enc.encode_bin(fl as u32, (fl + fs) as u32, 15);
}

/// What the coarse energy is coded against.
pub(super) struct Coarse {
    pub end: usize,
    pub channels: usize,
    pub lm: usize,
    /// The frame's size in bits.
    pub budget: i32,
    /// Bytes the frame may take, which bounds how fast the energy may fall.
    pub available: i32,
}

/// One way of coding the coarse energy, with (`intra`) or without the frame before: codes
/// `e` against `old`, which becomes the coded energies, with each band's error from the coded
/// value in `error`, and gives how far the values coded strayed from those wanted
/// (`quant_coarse_energy_impl`).
#[expect(
    clippy::indexing_slicing,
    reason = "channels run below 2 and bands below BANDS, the arrays' sizes"
)]
fn coarse_pass(
    enc: &mut Encoder,
    c: &Coarse,
    e: &Energies,
    old: &mut Energies,
    error: &mut Energies,
    intra: bool,
) -> i32 {
    if enc.tell() + 3 <= c.budget {
        enc.bit_logp(intra, 3);
    }
    let model = E_PROB_MODEL
        .get((c.lm * 2 + usize::from(intra)) * 42..)
        .unwrap_or_default();
    let (coef, beta) = if intra {
        (0.0, BETA_INTRA)
    } else {
        let at = |t: &[f32; 4]| t.get(c.lm).copied().unwrap_or(0.0);
        (at(&PRED_COEF), at(&BETA_COEF))
    };
    let max_decay = (0.125 * c.available as f32).min(16.0);
    let mut prev = [0f32; 2];
    let mut badness = 0;
    for band in 0..c.end.min(BANDS) {
        for ch in 0..c.channels.min(2) {
            let x = e[ch][band];
            let old_e = old[ch][band].max(-9.0);
            let f = x - coef * old_e - prev[ch];
            let mut qi = (0.5 + f).floor() as i32;
            let decay_bound = old[ch][band].max(-28.0) - max_decay;
            if qi < 0 && x < decay_bound {
                qi = (qi + (decay_bound - x) as i32).min(0);
            }
            let qi0 = qi;
            let tell = enc.tell();
            let bits_left = c.budget - tell - 3 * (c.channels * (c.end - band)) as i32;
            if band != 0 && bits_left < 30 {
                if bits_left < 24 {
                    qi = qi.min(1);
                }
                if bits_left < 16 {
                    qi = qi.max(-1);
                }
            }
            qi = code_one(enc, c.budget - tell, qi, model, band);
            error[ch][band] = f - qi as f32;
            badness += (qi0 - qi).abs();
            let q = qi as f32;
            old[ch][band] = coef * old_e + prev[ch] + q;
            prev[ch] = prev[ch] + q - beta * q;
        }
    }
    badness
}

/// Codes one band's coarse value `qi` with as much of the model as `room` bits allow, and gives
/// the value coded.
fn code_one(enc: &mut Encoder, room: i32, mut qi: i32, model: &[u8], band: usize) -> i32 {
    if room >= 15 {
        let pi = 2 * band.min(20);
        let fs = u32::from(model.get(pi).copied().unwrap_or(0)) << 7;
        let decay = u32::from(model.get(pi + 1).copied().unwrap_or(0)) << 6;
        laplace(enc, &mut qi, fs, decay);
    } else if room >= 2 {
        qi = qi.clamp(-1, 1);
        enc.icdf(
            ((2 * qi) ^ -i32::from(qi < 0)) as usize,
            &SMALL_ENERGY_ICDF,
            2,
        );
    } else if room >= 1 {
        qi = qi.min(0);
        enc.bit_logp(qi != 0, 1);
    } else {
        qi = -1;
    }
    qi
}

/// Codes the coarse energy of `e` against `old` both ways, keeping the way with less
/// distortion, or fewer bits at equal distortion (`quant_coarse_energy`). `old` becomes the
/// coded energies and `error` what each band's fine energy has left to code.
pub(super) fn coarse(
    enc: &mut Encoder,
    c: &Coarse,
    e: &Energies,
    old: &mut Energies,
    error: &mut Energies,
) {
    let two_pass = enc.tell() + 3 <= c.budget;
    let start = enc.clone();
    let mut old_intra = *old;
    let mut error_intra = [[0f32; BANDS]; 2];
    let badness1 = if two_pass {
        coarse_pass(enc, c, e, &mut old_intra, &mut error_intra, true)
    } else {
        0
    };
    let tell_intra = enc.tell_frac();
    let intra_state = std::mem::replace(enc, start);
    let badness2 = coarse_pass(enc, c, e, old, error, false);
    if two_pass && (badness1 < badness2 || (badness1 == badness2 && enc.tell_frac() > tell_intra)) {
        *enc = intra_state;
        *old = old_intra;
        *error = error_intra;
    }
}

/// Codes `fine[band]` raw bits of each band's energy left in `error` (4.3.2.2).
#[expect(
    clippy::indexing_slicing,
    reason = "channels run below 2 and bands below BANDS, the arrays' sizes"
)]
pub(super) fn fine(
    enc: &mut Encoder,
    old: &mut Energies,
    error: &mut Energies,
    fine: &[i32; BANDS],
    (end, channels): (usize, usize),
) {
    for (band, &bits) in fine.iter().enumerate().take(end) {
        if bits <= 0 {
            continue;
        }
        let frac = 1i32 << bits;
        for ch in 0..channels.min(2) {
            let q2 = (((error[ch][band] + 0.5) * frac as f32).floor() as i32).clamp(0, frac - 1);
            enc.bits(q2 as u32, bits as u32);
            let offset = (q2 as f32 + 0.5) * (1 << (14 - bits)) as f32 * (1.0 / 16384.0) - 0.5;
            old[ch][band] += offset;
            error[ch][band] -= offset;
        }
    }
}

/// Spends the `bits_left` at the end of the frame on one more bit of fine energy for the bands
/// that can take it, those of priority 0 first (`quant_energy_finalise`).
#[expect(
    clippy::indexing_slicing,
    reason = "channels run below 2 and bands below BANDS, the arrays' sizes"
)]
pub(super) fn finalise(
    enc: &mut Encoder,
    old: &mut Energies,
    error: &Energies,
    (fine, priority): (&[i32; BANDS], &[bool; BANDS]),
    mut bits_left: i32,
    (end, channels): (usize, usize),
) {
    for prio in [false, true] {
        for band in 0..end.min(BANDS) {
            if bits_left < channels as i32 {
                break;
            }
            if fine[band] >= MAX_FINE_BITS || priority[band] != prio {
                continue;
            }
            for ch in 0..channels.min(2) {
                let q2 = error[ch][band] >= 0.0;
                enc.bits(u32::from(q2), 1);
                let q2 = f32::from(u8::from(q2));
                old[ch][band] += (q2 - 0.5) * (1 << (14 - fine[band] - 1)) as f32 * (1.0 / 16384.0);
                bits_left -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests;
