//! The writer's mantissas for the adaptive hybrid transform (E.1.2.4, E.2.4.4): a random
//! `gaqmod` and gains, and for each bin a random vector or six random scalar codes, large ones
//! among them where a gain allows.

use super::{Rng, Writer};
use crate::eac3::aht::{GAQ_BITS, VQ_BITS};

/// Writes one channel's mantissas for all six blocks, whose high-efficiency pointers are `baps`.
///
/// For `hebap` 4 the index is never 0, and with `for_ffmpeg` it is written one less: ffmpeg's
/// decoder takes index `i` as row `i` + 1 of table E.3.4 (`docs/observations/eac3-decoding.md`),
/// so the copy it decodes for the references gives the vectors the specification's index does.
pub(crate) fn mantissas(w: &mut Writer, rng: &mut Rng, baps: &[u8], for_ffmpeg: bool) {
    let mode = rng.below(4);
    w.put(mode, 2);
    let last = if mode == 1 { 11 } else { 16 };
    let active: Vec<usize> = (0..baps.len())
        .filter(|&i| mode != 0 && (8..=last).contains(&baps[i]))
        .collect();
    let mut gains = vec![1u32; baps.len()];
    if mode == 3 {
        for triple in active.chunks(3) {
            let codes = [rng.below(3), rng.below(3), rng.below(3)];
            w.put(codes[0] * 9 + codes[1] * 3 + codes[2], 5);
            for (&i, &c) in triple.iter().zip(&codes) {
                gains[i] = 1 << c;
            }
        }
    } else {
        for &i in &active {
            let bit = rng.below(2);
            w.put(bit, 1);
            gains[i] = if bit == 0 {
                1
            } else if mode == 1 {
                2
            } else {
                4
            };
        }
    }
    for (&hebap, &gain) in baps.iter().zip(&gains) {
        match hebap {
            0 => {}
            4 => {
                let index = 1 + rng.below(31);
                w.put(index - u32::from(for_ffmpeg), 5);
            }
            1..=7 => {
                let bits = VQ_BITS[usize::from(hebap) - 1];
                w.put(rng.below(1 << bits), bits);
            }
            _ => (0..6).for_each(|_| scalar(w, rng, GAQ_BITS[usize::from(hebap) - 8], gain)),
        }
    }
}

/// One scalar mantissa of `m` bits and `gain`: never the most negative code, which with a gain
/// of 1 the symmetric quantizer leaves out and with 2 or 4 marks a large mantissa, written here
/// a quarter of the time.
fn scalar(w: &mut Writer, rng: &mut Rng, m: u32, gain: u32) {
    let code = |rng: &mut Rng, n: u32| loop {
        let c = rng.next() & ((1 << n) - 1);
        if c != 1 << (n - 1) {
            return c;
        }
    };
    if gain == 1 {
        let c = code(rng, m);
        return w.put(c, m);
    }
    let (small, large) = if gain == 2 {
        (m - 1, m - 1)
    } else {
        (m - 2, m)
    };
    if rng.below(4) == 0 {
        w.put(1 << (small - 1), small);
        w.put(rng.next() & ((1 << large) - 1), large);
    } else {
        let c = code(rng, small);
        w.put(c, small);
    }
}
