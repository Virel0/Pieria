//! WavPack's decorrelation passes (`docs/observations/wavpack-decorrelation.md`): each adds to
//! every residual a weighted prediction, from the channel's own earlier samples (terms 1 to 8,
//! 17 and 18) or, in stereo, from the other channel's (terms -1 to -3), and moves its weight by
//! its delta after every sample by the signs of the prediction and the residual. Arithmetic is
//! 32-bit and wraps, as ffmpeg's decoder's does.

/// The largest weight the cross-channel terms reach: 1.0, as weights count 1024ths.
const CLIP: i32 = 1024;

/// One pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Pass {
    /// The term: 1 to 8, 17, 18, or -1 to -3 (stereo only).
    pub(crate) term: i32,
    /// How far the weights move after each sample.
    pub(crate) delta: i32,
    /// Each channel's weight, 1024 for 1.0.
    pub(crate) weight: [i32; 2],
    /// Each channel's samples before the block: for terms 1 to 8 the term's count, oldest
    /// first; for 17 and 18 the last then the one before; for the negative terms one.
    pub(crate) samples: [[i32; 8]; 2],
}

/// The terms a pass may have.
pub(crate) fn valid(term: i32, stereo: bool) -> bool {
    matches!(term, 1..=8 | 17 | 18) || (stereo && matches!(term, -3..=-1))
}

/// `weight` times `sample`, scaled down by 1024 and rounded, computed whole and wrapped to 32
/// bits, as ffmpeg's decoder gives it for samples and weights of any size (measured with
/// crafted blocks whose samples pass 32 bits).
#[inline(always)]
pub(crate) fn apply(weight: i32, sample: i32) -> i32 {
    ((i64::from(weight) * i64::from(sample) + 512) >> 10) as i32
}

/// Moves `weight` by `delta` towards agreement of `source`'s and `result`'s signs.
/// Without branches on the data: where the signs go is hard to foresee.
#[inline(always)]
fn update(weight: i32, delta: i32, source: i32, result: i32) -> i32 {
    let direction = ((source ^ result) >> 31) | 1;
    let both = -i32::from(source != 0 && result != 0);
    weight.wrapping_add(direction.wrapping_mul(delta) & both)
}

/// [`update`], the weight kept within ±1024.
#[inline(always)]
fn update_clipped(weight: i32, delta: i32, source: i32, result: i32) -> i32 {
    if source == 0 || result == 0 {
        return weight;
    }
    if (source ^ result) < 0 {
        weight.wrapping_sub(delta).max(-CLIP)
    } else {
        weight.wrapping_add(delta).min(CLIP)
    }
}

/// Runs the passes over one channel's residuals, in place: `samples` holds every sample of the
/// block, `stride` apart from `first`.
pub(crate) fn own(samples: &mut [i32], stride: usize, first: usize, pass: &Pass, channel: usize) {
    let (Some(&history), Some(&start)) = (pass.samples.get(channel), pass.weight.get(channel))
    else {
        return;
    };
    let delta = pass.delta;
    let mut weight = start;
    let slots = samples.iter_mut().skip(first).step_by(stride.max(1));
    match pass.term {
        term @ (17 | 18) => {
            let [mut last, mut before, ..] = history;
            for slot in slots {
                let prediction = if term == 17 {
                    last.wrapping_mul(2).wrapping_sub(before)
                } else {
                    last.wrapping_mul(3).wrapping_sub(before) >> 1
                };
                before = last;
                let residual = *slot;
                last = residual.wrapping_add(apply(weight, prediction));
                weight = update(weight, delta, prediction, residual);
                *slot = last;
            }
        }
        term @ 1..=8 => {
            let mut ring = history;
            let mut m = 0usize;
            let ahead = term as usize;
            for slot in slots {
                let prediction = ring.get(m & 7).copied().unwrap_or(0);
                let residual = *slot;
                let sample = residual.wrapping_add(apply(weight, prediction));
                if let Some(r) = ring.get_mut((m + ahead) & 7) {
                    *r = sample;
                }
                weight = update(weight, delta, prediction, residual);
                *slot = sample;
                m = (m + 1) & 7;
            }
        }
        _ => {}
    }
}

/// Runs a cross-channel pass (term -1, -2 or -3) over interleaved stereo residuals, in place.
pub(crate) fn cross(pairs: &mut [i32], pass: &Pass) {
    let delta = pass.delta;
    let [mut weight_a, mut weight_b] = pass.weight;
    let mut sample_a = pass.samples.first().map_or(0, |s| s[0]);
    let mut sample_b = pass.samples.get(1).map_or(0, |s| s[0]);
    let (pairs, _) = pairs.as_chunks_mut::<2>();
    for [a, b] in pairs.iter_mut() {
        let (ra, rb) = (*a, *b);
        match pass.term {
            -1 => {
                let out_a = ra.wrapping_add(apply(weight_a, sample_a));
                weight_a = update_clipped(weight_a, delta, sample_a, ra);
                let out_b = rb.wrapping_add(apply(weight_b, out_a));
                weight_b = update_clipped(weight_b, delta, out_a, rb);
                (*a, *b) = (out_a, out_b);
                sample_a = out_b;
            }
            -2 => {
                let out_b = rb.wrapping_add(apply(weight_b, sample_b));
                weight_b = update_clipped(weight_b, delta, sample_b, rb);
                let out_a = ra.wrapping_add(apply(weight_a, out_b));
                weight_a = update_clipped(weight_a, delta, out_b, ra);
                (*a, *b) = (out_a, out_b);
                sample_b = out_a;
            }
            _ => {
                let out_a = ra.wrapping_add(apply(weight_a, sample_a));
                weight_a = update_clipped(weight_a, delta, sample_a, ra);
                let out_b = rb.wrapping_add(apply(weight_b, sample_b));
                weight_b = update_clipped(weight_b, delta, sample_b, rb);
                (*a, *b) = (out_a, out_b);
                sample_b = out_a;
                sample_a = out_b;
            }
        }
    }
}

#[cfg(test)]
mod tests;
