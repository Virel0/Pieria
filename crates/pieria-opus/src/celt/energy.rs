//! Band energies (RFC 6716, 4.3.2): the coarse energy, coded with a Laplace model around a
//! prediction from the frame before and the band below, then the fine energy in raw bits, and
//! the bits left over at the end of the frame.

use super::tables::{BETA_COEF, BETA_INTRA, E_MEANS, E_PROB_MODEL, PRED_COEF, SMALL_ENERGY_ICDF};
use super::{BANDS, MAX_FINE_BITS};
use crate::range::RangeDecoder;

/// A value from the Laplace-like distribution of the coarse energy, whose probability of 0 is
/// `fs` and whose tail decays by `decay`, both out of 32768 (4.3.2.1).
pub(super) fn laplace(rd: &mut RangeDecoder<'_>, mut fs: u32, decay: u32) -> i32 {
    // The least probability any value has, and how many values each side always keep it.
    const MINP: u32 = 1;
    const NMIN: u32 = 16;
    let mut val = 0i32;
    let fm = rd.decode_bin(15);
    let mut fl = 0;
    if fm >= fs {
        val += 1;
        fl = fs;
        fs = (((32768 - MINP * (2 * NMIN) - fs) * (16384 - decay)) >> 15) + MINP;
        while fs > MINP && fm >= fl + 2 * fs {
            fs *= 2;
            fl += fs;
            fs = (((fs - 2 * MINP) * decay) >> 15) + MINP;
            val += 1;
        }
        if fs <= MINP {
            let di = (fm - fl) >> 1;
            val += di as i32;
            fl += 2 * di * MINP;
        }
        if fm < fl + fs {
            val = -val;
        } else {
            fl += fs;
        }
    }
    rd.update(fl, (fl + fs).min(32768), 32768);
    val
}

/// Decodes the coarse energy of bands `start..end` into `old`, which holds the energies of the
/// frame before for each channel (4.3.2.1).
pub(super) fn coarse(
    rd: &mut RangeDecoder<'_>,
    old: &mut [[f32; BANDS]; 2],
    range: (usize, usize),
    intra: bool,
    channels: usize,
    lm: usize,
) {
    let (start, end) = range;
    let model = E_PROB_MODEL
        .get((lm * 2 + usize::from(intra)) * 42..)
        .unwrap_or_default();
    let (coef, beta) = if intra {
        (0.0, BETA_INTRA)
    } else {
        let at = |t: &[f32; 4]| t.get(lm).copied().unwrap_or(0.0);
        (at(&PRED_COEF), at(&BETA_COEF))
    };
    let budget = rd.storage() as i32 * 8;
    let mut prev = [0f32; 2];
    for band in start..end {
        for (energies, p) in old.iter_mut().zip(prev.iter_mut()).take(channels) {
            let tell = rd.tell();
            let qi = if budget - tell >= 15 {
                let pi = 2 * band.min(20);
                let fs = u32::from(model.get(pi).copied().unwrap_or(0)) << 7;
                let decay = u32::from(model.get(pi + 1).copied().unwrap_or(0)) << 6;
                laplace(rd, fs, decay)
            } else if budget - tell >= 2 {
                let qi = rd.icdf(&SMALL_ENERGY_ICDF, 2) as i32;
                (qi >> 1) ^ -(qi & 1)
            } else if budget - tell >= 1 {
                -i32::from(rd.bit_logp(1))
            } else {
                -1
            };
            let q = qi as f32;
            let Some(e) = energies.get_mut(band) else {
                continue;
            };
            *e = e.max(-9.0);
            *e = coef * *e + *p + q;
            *p = *p + q - beta * q;
        }
    }
}

/// Adds the fine energy, `fine[band]` raw bits per channel (4.3.2.2).
pub(super) fn fine(
    rd: &mut RangeDecoder<'_>,
    old: &mut [[f32; BANDS]; 2],
    range: (usize, usize),
    fine: &[i32; BANDS],
    channels: usize,
) {
    for band in range.0..range.1 {
        let bits = fine.get(band).copied().unwrap_or(0);
        if bits <= 0 {
            continue;
        }
        for energies in old.iter_mut().take(channels) {
            let q2 = rd.bits(bits as u32) as f32;
            let offset = (q2 + 0.5) * (1 << (14 - bits)) as f32 * (1.0 / 16384.0) - 0.5;
            if let Some(e) = energies.get_mut(band) {
                *e += offset;
            }
        }
    }
}

/// Spends the bits left at the end of the frame on one more bit of fine energy for the bands
/// that can take it, those of priority 0 first (4.3.2.2).
pub(super) fn finalise(
    rd: &mut RangeDecoder<'_>,
    old: &mut [[f32; BANDS]; 2],
    range: (usize, usize),
    fine: &[i32; BANDS],
    priority: &[bool; BANDS],
    mut bits_left: i32,
    channels: usize,
) {
    for prio in [false, true] {
        for band in range.0..range.1 {
            if bits_left < channels as i32 {
                break;
            }
            let bits = fine.get(band).copied().unwrap_or(0);
            if bits >= MAX_FINE_BITS || priority.get(band).copied() != Some(prio) {
                continue;
            }
            for energies in old.iter_mut().take(channels) {
                let q2 = rd.bits(1) as f32;
                let offset = (q2 - 0.5) * (1 << (14 - bits - 1)) as f32 * (1.0 / 16384.0);
                if let Some(e) = energies.get_mut(band) {
                    *e += offset;
                }
                bits_left -= 1;
            }
        }
    }
}

/// Turns the log2 energies of bands `start..end` into amplitudes; other bands get 0. The
/// energy is capped at 2^32, as RFC 8251 (section 8) does, so no amplitude is infinite.
pub(super) fn amplitudes(
    old: &[[f32; BANDS]; 2],
    out: &mut [[f32; BANDS]; 2],
    range: (usize, usize),
    channels: usize,
) {
    for (energies, amps) in old.iter().zip(out.iter_mut()).take(channels) {
        for (band, (&e, amp)) in energies.iter().zip(amps.iter_mut()).enumerate() {
            *amp = if band >= range.0 && band < range.1 {
                let lg = (e + E_MEANS.get(band).copied().unwrap_or(0.0)).min(32.0);
                lg.exp2()
            } else {
                0.0
            };
        }
    }
}
