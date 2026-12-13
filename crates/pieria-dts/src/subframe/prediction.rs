//! ADPCM prediction (ETSI TS 102 114, C.3.3) and high-frequency vector quantization (5.6), with
//! the code books D.10 leaves out, measured from ffmpeg's decoder
//! (`docs/observations/dts-tables.md`).

use crate::header::{BANDS, CHANNELS};
use crate::sample::Sample;
use crate::tables::{ADPCM, HIGH_FREQUENCY};

use super::SLOTS;

/// Prediction coefficients per subband.
const ORDER: usize = 4;

/// Each channel's last four subband samples of the frame before, oldest first, by subband: the
/// history ADPCM prediction carries over when `HFLAG` is set.
pub(crate) type History<S = f32> = [[[S; ORDER]; BANDS]; CHANNELS];

/// The prediction coefficients of `PVQ` index `index` (D.10.1: entries over 2^13). Predicted
/// samples are kept to 24 bits (`Sample::predict`), as ffmpeg's decoder keeps every subband
/// sample: the specification sets no bound, and a code book vector that isn't stable would
/// otherwise grow without one from frame to frame.
pub(super) fn coefficients(index: u16) -> [i16; ORDER] {
    ADPCM.get(usize::from(index)).copied().unwrap_or_default()
}

/// Adds to subband `n`'s samples at slots `at` to `at + len` the prediction of each from the
/// four before it (C.3.3), the frame's first slots predicted from `before`.
pub(super) fn inverse<S: Sample>(
    channel: &mut [[S; BANDS]; SLOTS],
    before: &[[S; ORDER]; BANDS],
    n: usize,
    at: usize,
    len: usize,
    c: [i16; ORDER],
) {
    let history = before.get(n).copied().unwrap_or_default();
    for t in at..at + len {
        let mut earlier = [S::default(); ORDER];
        for (j, e) in earlier.iter_mut().enumerate() {
            let x = match t.checked_sub(j + 1) {
                Some(u) => channel.get(u).and_then(|slot| slot.get(n)),
                // Slot t − j − 1 of the frame is slot t + 3 − j of the history.
                None => history.get(t + ORDER - 1 - j),
            };
            *e = x.copied().unwrap_or_default();
        }
        if let Some(x) = channel.get_mut(t).and_then(|slot| slot.get_mut(n)) {
            *x = S::predict(*x, c, earlier);
        }
    }
}

/// Writes the first `len` samples of `HFREQ` vector `index`, times `scale`, to subband `n` from
/// slot `at` (D.10.2: elements over 2^4).
pub(super) fn vector<S: Sample>(
    channel: &mut [[S; BANDS]; SLOTS],
    n: usize,
    at: usize,
    len: usize,
    index: u16,
    scale: u32,
) {
    let Some(elements) = HIGH_FREQUENCY.get(usize::from(index)) else {
        return;
    };
    let slots = channel.iter_mut().skip(at).take(len);
    for (slot, &e) in slots.zip(elements) {
        if let Some(x) = slot.get_mut(n) {
            *x = S::vector(e, scale);
        }
    }
}

/// The last four slots of each channel's subbands in a frame of `blocks` slots, for the next.
pub(crate) fn keep<S: Sample>(
    subbands: &super::Subbands<S>,
    blocks: usize,
    history: &mut History<S>,
) {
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
