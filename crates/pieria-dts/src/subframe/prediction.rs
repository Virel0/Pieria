//! ADPCM prediction (ETSI TS 102 114, C.3.3) and high-frequency vector quantization (5.6), with
//! the code books D.10 leaves out, measured from ffmpeg's decoder
//! (`docs/observations/dts-tables.md`).

use crate::header::{BANDS, CHANNELS};
use crate::tables::{ADPCM, HIGH_FREQUENCY};

use super::SLOTS;

/// Prediction coefficients per subband.
const ORDER: usize = 4;

/// Each channel's last four subband samples of the frame before, oldest first, by subband: the
/// history ADPCM prediction carries over when `HFLAG` is set.
pub(crate) type History = [[[f32; ORDER]; BANDS]; CHANNELS];

/// Predicted samples are kept to 24 bits, as ffmpeg's decoder keeps every subband sample: the
/// specification sets no bound, and a code book vector that isn't stable would otherwise grow
/// without one from frame to frame.
const HIGHEST: f32 = 8_388_607.0;
const LOWEST: f32 = -8_388_608.0;

/// The prediction coefficients of `PVQ` index `index` (D.10.1: entries over 2^13).
pub(super) fn coefficients(index: u16) -> [f32; ORDER] {
    let entry = ADPCM.get(usize::from(index)).copied().unwrap_or_default();
    entry.map(|c| f32::from(c) / 8192.0)
}

/// Adds to subband `n`'s samples at slots `at` to `at + len` the prediction of each from the
/// four before it (C.3.3), the frame's first slots predicted from `before`.
pub(super) fn inverse(
    channel: &mut [[f32; BANDS]; SLOTS],
    before: &[[f32; ORDER]; BANDS],
    n: usize,
    at: usize,
    len: usize,
    c: [f32; ORDER],
) {
    let history = before.get(n).copied().unwrap_or_default();
    for t in at..at + len {
        let mut prediction = 0.0;
        for (j, &cj) in c.iter().enumerate() {
            let earlier = match t.checked_sub(j + 1) {
                Some(u) => channel.get(u).and_then(|slot| slot.get(n)),
                // Slot t − j − 1 of the frame is slot t + 3 − j of the history.
                None => history.get(t + ORDER - 1 - j),
            };
            prediction += cj * earlier.copied().unwrap_or(0.0);
        }
        if let Some(x) = channel.get_mut(t).and_then(|slot| slot.get_mut(n)) {
            *x = (*x + prediction).clamp(LOWEST, HIGHEST);
        }
    }
}

/// Writes the first `len` samples of `HFREQ` vector `index`, times `scale`, to subband `n` from
/// slot `at` (D.10.2: elements over 2^4).
pub(super) fn vector(
    channel: &mut [[f32; BANDS]; SLOTS],
    n: usize,
    at: usize,
    len: usize,
    index: u16,
    scale: f32,
) {
    let Some(elements) = HIGH_FREQUENCY.get(usize::from(index)) else {
        return;
    };
    let slots = channel.iter_mut().skip(at).take(len);
    for (slot, &e) in slots.zip(elements) {
        if let Some(x) = slot.get_mut(n) {
            *x = f32::from(e) / 16.0 * scale;
        }
    }
}

/// The last four slots of each channel's subbands in a frame of `blocks` slots, for the next.
pub(crate) fn keep(subbands: &super::Subbands, blocks: usize, history: &mut History) {
    let from = blocks.saturating_sub(ORDER);
    for (channel, kept) in subbands.iter().zip(history.iter_mut()) {
        for (j, slot) in channel.iter().skip(from).take(ORDER).enumerate() {
            for (band, &x) in kept.iter_mut().zip(slot) {
                if let Some(h) = band.get_mut(j) {
                    *h = x;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
