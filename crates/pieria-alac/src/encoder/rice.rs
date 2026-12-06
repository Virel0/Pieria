//! ALAC's entropy coder run forward (`docs/observations/alac-entropy.md`): each residual
//! folded to a value and coded with the parameter its history gives, runs of zeros counted
//! where the history falls low, exactly as `crate::rice` reads them back.

use crate::rice::{
    Coder, HISTORY_CEILING, HISTORY_SHIFT, PARAMETER_BIAS, PREFIX_LIMIT, ZERO_RUN_BELOW,
    ZERO_RUN_BITS, log2,
};

use super::writer::BitWriter;

/// Writes one value `v` with parameter `k`, or whole in `width` bits after a full prefix.
#[inline(always)]
fn value(w: &mut BitWriter, v: u32, k: u32, width: u32) {
    let m = (1u32 << k) - 1;
    let q = v / m;
    if q >= PREFIX_LIMIT {
        w.put((1 << PREFIX_LIMIT) - 1, PREFIX_LIMIT);
        w.put(v, width);
        return;
    }
    // `q` ones and a zero, then the remainder: `k - 1` zero bits for 0, else itself plus one
    // in `k` bits, so its first `k - 1` bits are never all zero. With `q` under 9 and `k` at
    // most 23, the whole code fits one write.
    let prefix = (1u32 << (q + 1)) - 2;
    let r = v % m;
    if r == 0 {
        w.put(prefix << (k - 1), q + k);
    } else {
        w.put((prefix << k) | (r + 1), q + 1 + k);
    }
}

/// A residual's value: twice it, or twice its size less one where it's negative.
#[inline(always)]
pub(crate) fn fold(r: i32) -> u32 {
    (r.wrapping_shl(1) ^ (r >> 31)) as u32
}

/// Codes `residuals`, each within `width` bits as a two's complement number (`width` at most
/// 32), into `sink`.
pub(crate) fn code(residuals: &[i32], width: u32, coder: Coder, sink: &mut BitWriter) {
    let n = residuals.len();
    let mut history = coder.mb;
    let mut modifier = 0;
    let mut i = 0;
    while let Some(&r) = residuals.get(i) {
        let k = log2((history >> HISTORY_SHIFT) + PARAMETER_BIAS).min(coder.kb);
        let v = fold(r);
        // After a run of zeros the value can't be 0, so it's coded one less.
        value(sink, v.wrapping_sub(modifier), k, width);
        modifier = 0;
        i += 1;
        history = if v > HISTORY_CEILING {
            HISTORY_CEILING
        } else {
            history
                .wrapping_add(v.wrapping_mul(coder.pb))
                .wrapping_sub(history.wrapping_mul(coder.pb) >> HISTORY_SHIFT)
        };
        if history < ZERO_RUN_BELOW && i < n {
            let k = (history.leading_zeros() + ((history + 16) >> 6)).saturating_sub(24);
            let rest = residuals.get(i..).unwrap_or_default();
            // Frames hold at most 65,535 samples, so a run fits its 16 bits.
            let zeros = rest.iter().take_while(|&&r| r == 0).count();
            value(sink, zeros as u32, k.max(1), ZERO_RUN_BITS);
            i += zeros;
            modifier = 1;
            history = 0;
        }
    }
}

#[cfg(test)]
mod tests;
