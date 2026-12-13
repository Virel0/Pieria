//! The encoder's analysis of a frame, as the reference's float encoder makes it: whether the
//! frame has a transient, each band's time-frequency resolution, the spreading, the allocation
//! trim, dual stereo and the bands' boosts. None of these are normative; they are what the
//! reference encoder decides (`docs/decisions/opus-encoder.md`). Their constants (the
//! filters, thresholds, biases and weights) are copied from its code; `LICENSE-RFC6716` holds the
//! notice they came with.

use crate::celt::alloc::start_bin;
use crate::celt::band::haar;
use crate::celt::tables::TF_SELECT;
use crate::celt::{BANDS, OVERLAP};
use crate::range::encoder::Encoder;

/// The spreading choices (4.3.4.3).
pub(super) const SPREAD_NONE: u32 = 0;
pub(super) const SPREAD_LIGHT: u32 = 1;
pub(super) const SPREAD_NORMAL: u32 = 2;
pub(super) const SPREAD_AGGRESSIVE: u32 = 3;

/// The bins of band `band` at `lm`.
fn bins(band: usize, lm: usize) -> std::ops::Range<usize> {
    let at = |b: usize| usize::try_from(start_bin(b)).unwrap_or(0) << lm;
    at(band)..at(band + 1)
}

/// Whether the `len` samples of each channel's input (its overlap with the frame before, then
/// the frame) hold an attack: a block of the high-passed signal far above the quiet before it,
/// or far above what follows (`transient_analysis`).
pub(super) fn transient(input: [&[f32]; 2], len: usize, channels: usize) -> bool {
    let block = OVERLAP / 2;
    let blocks = len / block;
    let mut mem = (0f32, 0f32);
    let mut peaks = Vec::with_capacity(blocks);
    let mut peak = 0f32;
    for i in 0..blocks * block {
        let x = input[0].get(i).copied().unwrap_or(0.0)
            + if channels == 2 {
                input[1].get(i).copied().unwrap_or(0.0)
            } else {
                0.0
            };
        // The high-pass (1 - 2z^-1 + z^-2) / (1 - z^-1 + z^-2 / 2); its first samples, from no
        // memory, are left out.
        let y = mem.0 + x;
        mem = (mem.1 + y - 2.0 * x, x - 0.5 * y);
        let y = if i < 12 { 0.0 } else { y };
        peak = peak.max(y.abs());
        if i % block == block - 1 {
            peaks.push(peak);
            peak = 0.0;
        }
    }
    for (i, &bin) in peaks.iter().enumerate() {
        let (t1, t2, t3) = (0.15 * bin, 0.4 * bin, 0.15 * bin);
        let mut conseq = 0;
        let mut before = false;
        for &b in peaks.iter().take(i) {
            if b < t1 {
                conseq += 1;
            }
            if b < t2 {
                conseq += 1;
            } else {
                conseq = 0;
            }
        }
        before |= conseq >= 3;
        conseq = 0;
        for &b in peaks.iter().skip(i + 1) {
            if b < t3 {
                conseq += 1;
            } else {
                conseq = 0;
            }
        }
        if before || conseq >= 7 {
            return true;
        }
    }
    false
}

/// The L1 norm of `x` seen as `1 << lm` interleaved blocks, with a bias towards fewer blocks
/// (`l1_metric`).
fn l1_metric(x: &[f32], lm: usize, width: usize) -> f32 {
    use std::f32::consts::FRAC_1_SQRT_2;
    const SQRT_M_1: [f32; 4] = [1.0, FRAC_1_SQRT_2, 0.5, FRAC_1_SQRT_2 / 2.0];
    let blocks = 1 << lm;
    let mut l1 = 0f32;
    for i in 0..blocks {
        let l2: f32 = x.iter().skip(i).step_by(blocks).map(|v| v * v).sum();
        l1 += l2.sqrt();
    }
    l1 *= SQRT_M_1.get(lm).copied().unwrap_or(1.0);
    let bias = lm as f32
        * match width {
            1 => 0.12,
            2 => 0.05,
            _ => 0.02,
        };
    l1 + bias * l1
}

/// Each band's best time-frequency change, chosen by a Viterbi pass against the cost of
/// changing it between bands, and the sum of the changes the bands want; `tf_select` is always
/// 0, as the reference has it (`tf_analysis`).
pub(super) fn tf_analysis(
    x: [&[f32]; 2],
    end: usize,
    channels: usize,
    transient: bool,
    bytes: i32,
    lm: usize,
) -> ([i32; BANDS], i32) {
    let mut tf_res = [i32::from(transient); BANDS];
    if bytes < 15 * channels as i32 {
        return (tf_res, 0);
    }
    let lambda = match bytes {
        ..40 => 12,
        40..60 => 6,
        60..100 => 4,
        _ => 3,
    };
    let mut metric = [0i32; BANDS];
    let mut tmp = [0f32; 176];
    let mut sum = 0;
    for (i, m) in metric.iter_mut().enumerate().take(end) {
        let range = bins(i, lm);
        let n = range.len();
        let Some(tmp) = tmp.get_mut(..n) else {
            continue;
        };
        for (j, t) in tmp.iter_mut().enumerate() {
            let at = range.start + j;
            *t = x[0].get(at).copied().unwrap_or(0.0)
                + if channels == 2 {
                    x[1].get(at).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
        }
        let mut best = l1_metric(tmp, if transient { lm } else { 0 }, n >> lm);
        let mut best_level = 0;
        for k in 0..lm {
            let blocks = if transient {
                haar(tmp, n >> (lm - k), 1 << (lm - k));
                lm - k - 1
            } else {
                haar(tmp, n >> k, 1 << k);
                k + 1
            };
            let l1 = l1_metric(tmp, blocks, n >> lm);
            if l1 < best {
                best = l1;
                best_level = k as i32 + 1;
            }
        }
        *m = if transient { best_level } else { -best_level };
        sum += *m;
    }
    viterbi(&metric, end, transient, lambda, lm, &mut tf_res);
    (tf_res, sum)
}

/// The changes, 0 or 1 per band, that best follow `metric` at a cost of `lambda` per switch.
fn viterbi(
    metric: &[i32; BANDS],
    end: usize,
    transient: bool,
    lambda: i32,
    lm: usize,
    tf_res: &mut [i32; BANDS],
) {
    let row = TF_SELECT.get(lm).copied().unwrap_or_default();
    let t = 4 * usize::from(transient);
    let target = |flag: usize| i32::from(row.get(t + flag).copied().unwrap_or(0));
    let mut path0 = [0i32; BANDS];
    let mut path1 = [0i32; BANDS];
    let mut cost0 = 0;
    let mut cost1 = if transient { 0 } else { lambda };
    for i in 1..end.min(BANDS) {
        let (from0, from1) = (cost0, cost1 + lambda);
        let curr0 = from0.min(from1);
        let p0 = i32::from(from0 >= from1);
        let (from0, from1) = (cost0 + lambda, cost1);
        let curr1 = from0.min(from1);
        let p1 = i32::from(from0 >= from1);
        if let (Some(a), Some(b)) = (path0.get_mut(i), path1.get_mut(i)) {
            (*a, *b) = (p0, p1);
        }
        let m = metric.get(i).copied().unwrap_or(0);
        cost0 = curr0 + (m - target(0)).abs();
        cost1 = curr1 + (m - target(1)).abs();
    }
    let last = end.clamp(1, BANDS) - 1;
    let mut curr = i32::from(cost0 >= cost1);
    if let Some(r) = tf_res.get_mut(last) {
        *r = curr;
    }
    for i in (0..last).rev() {
        let path = if curr == 1 { &path1 } else { &path0 };
        curr = path.get(i + 1).copied().unwrap_or(0);
        if let Some(r) = tf_res.get_mut(i) {
            *r = curr;
        }
    }
}

/// Codes the bands' time-frequency changes and `select`, as far as the frame has room, and
/// turns `tf_res` into the changes the decoder will apply (`tf_encode`, 4.3.4.5).
pub(super) fn tf_encode(
    enc: &mut Encoder,
    end: usize,
    transient: bool,
    tf_res: &mut [i32; BANDS],
    lm: usize,
    select: usize,
) {
    let mut budget = enc.storage() as u32 * 8;
    let mut tell = enc.tell() as u32;
    let mut logp = if transient { 2 } else { 4 };
    let select_rsv = lm > 0 && tell + logp < budget;
    budget -= u32::from(select_rsv);
    let mut curr = 0;
    let mut changed = 0;
    for res in tf_res.iter_mut().take(end) {
        if tell + logp <= budget {
            enc.bit_logp(*res ^ curr != 0, logp);
            tell = enc.tell() as u32;
            curr = *res;
            changed |= curr;
        } else {
            *res = curr;
        }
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
    let select = if select_rsv && pick(0, changed) != pick(1, changed) {
        enc.bit_logp(select != 0, 1);
        select
    } else {
        0
    };
    for res in tf_res.iter_mut().take(end) {
        *res = pick(select, *res);
    }
}

/// What the spreading decision keeps from frame to frame.
#[derive(Debug, Clone)]
pub(super) struct Spreading {
    pub average: i32,
    pub hf_average: i32,
    pub tapset: usize,
    pub last: u32,
}

/// How much to spread the shapes, from how peaky the bands are, with hysteresis; and, when
/// `update_hf`, the post-filter's tap set from the top bands (`spreading_decision`).
pub(super) fn spreading(
    x: [&[f32]; 2],
    s: &mut Spreading,
    update_hf: bool,
    end: usize,
    channels: usize,
    lm: usize,
) -> u32 {
    if bins(end.saturating_sub(1), lm).len() <= 8 {
        return SPREAD_NONE;
    }
    let (mut sum, mut bands, mut hf_sum) = (0i32, 0i32, 0i32);
    for ch in x.iter().take(channels) {
        for i in 0..end {
            let range = bins(i, lm);
            let n = range.len();
            if n <= 8 {
                continue;
            }
            let mut count = [0i32; 3];
            for &v in ch.get(range).unwrap_or_default() {
                let x2n = v * v * n as f32;
                count[0] += i32::from(x2n < 0.25);
                count[1] += i32::from(x2n < 0.0625);
                count[2] += i32::from(x2n < 0.015_625);
            }
            if i > BANDS - 4 {
                hf_sum += 32 * (count[1] + count[0]) / n as i32;
            }
            let n = n as i32;
            let tmp = i32::from(2 * count[2] >= n)
                + i32::from(2 * count[1] >= n)
                + i32::from(2 * count[0] >= n);
            sum += tmp * 256;
            bands += 1;
        }
    }
    if update_hf {
        if hf_sum != 0 {
            hf_sum /= (channels as i32 * (4 - BANDS as i32 + end as i32)).max(1);
        }
        s.hf_average = (s.hf_average + hf_sum) >> 1;
        let mut hf = s.hf_average;
        match s.tapset {
            2 => hf += 4,
            0 => hf -= 4,
            _ => {}
        }
        s.tapset = match hf {
            23.. => 2,
            19..=22 => 1,
            _ => 0,
        };
    }
    sum /= bands.max(1);
    sum = (sum + s.average) >> 1;
    s.average = sum;
    sum = (3 * sum + (((3 - s.last as i32) << 7) + 64) + 2) >> 2;
    match sum {
        ..80 => SPREAD_AGGRESSIVE,
        80..256 => SPREAD_NORMAL,
        256..384 => SPREAD_LIGHT,
        _ => SPREAD_NONE,
    }
}

/// The allocation trim, from the channels' correlation at low frequencies and the spectral
/// tilt (`alloc_trim_analysis`).
pub(super) fn trim(
    x: [&[f32]; 2],
    log_e: &[[f32; BANDS]; 2],
    end: usize,
    lm: usize,
    channels: usize,
) -> i32 {
    let mut trim = 5;
    if channels == 2 {
        let mut sum = 0f32;
        for i in 0..8 {
            let range = bins(i, lm);
            let a = x[0].get(range.clone()).unwrap_or_default();
            let b = x[1].get(range).unwrap_or_default();
            sum += a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
        }
        sum *= 1.0 / 8.0;
        trim -= match sum {
            s if s > 0.995 => 4,
            s if s > 0.92 => 3,
            s if s > 0.85 => 2,
            s if s > 0.8 => 1,
            _ => 0,
        };
    }
    let mut diff = 0f32;
    for log in log_e.iter().take(channels) {
        for (i, &e) in log.iter().enumerate().take(end.saturating_sub(1)) {
            diff += e * (2 + 2 * i as i32 - BANDS as i32) as f32;
        }
    }
    diff /= (2 * channels * end.saturating_sub(1).max(1)) as f32;
    if diff > 2.0 {
        trim -= 1;
    }
    if diff > 8.0 {
        trim -= 1;
    }
    if diff < -4.0 {
        trim += 1;
    }
    if diff < -10.0 {
        trim += 1;
    }
    trim.clamp(0, 10)
}

/// Whether to code the channels apart (dual stereo) rather than as mid and side: when left and
/// right look cheaper than mid and side by their L1 norms (`stereo_analysis`).
pub(super) fn dual_stereo(x: [&[f32]; 2], lm: usize) -> bool {
    let (mut lr, mut ms) = (1e-15f32, 1e-15f32);
    for i in 0..13 {
        let range = bins(i, lm);
        let a = x[0].get(range.clone()).unwrap_or_default();
        let b = x[1].get(range).unwrap_or_default();
        for (&l, &r) in a.iter().zip(b) {
            lr += l.abs() + r.abs();
            ms += (l + r).abs() + (l - r).abs();
        }
    }
    ms *= std::f32::consts::FRAC_1_SQRT_2;
    let thetas = if lm <= 1 { 5 } else { 13 };
    let width = (start_bin(13) << (lm + 1)) as f32;
    (width + thetas as f32) * ms > width * lr
}

/// Each band's wish for a boost, in steps: one or two where its energy stands well above its
/// neighbours' (the dynamic allocation of the reference's encoder).
pub(super) fn boosts(
    log_e: &[[f32; BANDS]; 2],
    end: usize,
    channels: usize,
    lm: usize,
) -> [i32; BANDS] {
    let (t1, t2) = if lm <= 1 { (3.0, 5.0) } else { (2.0, 4.0) };
    let mut offsets = [0; BANDS];
    let peak = |e: &[f32; BANDS], i: usize| {
        let at = |j: usize| e.get(j).copied().unwrap_or(0.0);
        2.0 * at(i) - at(i - 1) - at(i + 1)
    };
    for (i, o) in offsets
        .iter_mut()
        .enumerate()
        .take(end.saturating_sub(1))
        .skip(1)
    {
        let mut d2 = peak(&log_e[0], i);
        if channels == 2 {
            d2 = 0.5 * (d2 + peak(&log_e[1], i));
        }
        *o = i32::from(d2 > t1) + i32::from(d2 > t2);
    }
    offsets
}

#[cfg(test)]
mod tests;
