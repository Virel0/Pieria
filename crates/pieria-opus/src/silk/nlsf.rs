//! Line spectral frequencies to prediction coefficients (RFC 6716, 4.2.7.5): the two-stage
//! codebook, the residual's prediction and weighting, stabilization, and the conversion to a
//! stable linear prediction filter (`NLSF_decode.c`, `NLSF_stabilize.c`, `NLSF2A.c`,
//! `LPC_inv_pred_gain.c`).

use super::fixed::{
    clz32, inverse32_var_q, rshift_round, rshift_round64, sat16, smlawb, smmul, smulbb, smulww,
    sqrt_approx,
};
use super::nlsf_tables::{
    CB1_ICDF_NB_MB, CB1_ICDF_WB, CB1_NB_MB_Q8, CB1_WB_Q8, CB2_ICDF_NB_MB, CB2_ICDF_WB,
    CB2_SELECT_NB_MB, CB2_SELECT_WB, DELTA_MIN_NB_MB_Q15, DELTA_MIN_WB_Q15, PRED_NB_MB_Q8,
    PRED_WB_Q8,
};
use super::tables::LSF_COS_Q12;

/// The most coefficients a filter has.
pub(super) const MAX_ORDER: usize = 16;

/// One of the two codebooks (`silk_NLSF_CB_struct`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Codebook {
    pub vectors: usize,
    pub order: usize,
    quant_step_q16: i32,
    cb1_q8: &'static [u8],
    pub cb1_icdf: &'static [u8],
    pred_q8: &'static [u8],
    ec_sel: &'static [u8],
    pub ec_icdf: &'static [u8],
    delta_min: &'static [i16],
}

/// Narrowband and mediumband's codebook, of order 10.
pub(super) const NB_MB: Codebook = Codebook {
    vectors: 32,
    order: 10,
    quant_step_q16: 11796,
    cb1_q8: &CB1_NB_MB_Q8,
    cb1_icdf: &CB1_ICDF_NB_MB,
    pred_q8: &PRED_NB_MB_Q8,
    ec_sel: &CB2_SELECT_NB_MB,
    ec_icdf: &CB2_ICDF_NB_MB,
    delta_min: &DELTA_MIN_NB_MB_Q15,
};

/// Wideband's codebook, of order 16.
pub(super) const WB: Codebook = Codebook {
    vectors: 32,
    order: 16,
    quant_step_q16: 9830,
    cb1_q8: &CB1_WB_Q8,
    cb1_icdf: &CB1_ICDF_WB,
    pred_q8: &PRED_WB_Q8,
    ec_sel: &CB2_SELECT_WB,
    ec_icdf: &CB2_ICDF_WB,
    delta_min: &DELTA_MIN_WB_Q15,
};

impl Codebook {
    /// The stage-two distributions' offsets and the prediction weights for stage-one vector
    /// `index` (`silk_NLSF_unpack`).
    pub(super) fn unpack(&self, index: usize) -> ([u16; MAX_ORDER], [u8; MAX_ORDER]) {
        let mut ec_ix = [0u16; MAX_ORDER];
        let mut pred = [0u8; MAX_ORDER];
        let sel = self
            .ec_sel
            .get(index * self.order / 2..)
            .unwrap_or_default();
        let at = |i: usize| self.pred_q8.get(i).copied().unwrap_or(0);
        for (i, &entry) in (0..self.order).step_by(2).zip(sel) {
            let (e0, e1) = (
                u16::from((entry >> 1) & 7) * 9,
                u16::from((entry >> 5) & 7) * 9,
            );
            if let (Some([x, y]), Some([p, q])) = (ec_ix.get_mut(i..i + 2), pred.get_mut(i..i + 2))
            {
                (*x, *y) = (e0, e1);
                *p = at(i + usize::from(entry & 1) * (self.order - 1));
                *q = at(i + usize::from((entry >> 4) & 1) * (self.order - 1) + 1);
            }
        }
        (ec_ix, pred)
    }

    /// The line spectral frequencies in Q15 that `indices` code (`silk_NLSF_decode`).
    #[expect(
        clippy::indexing_slicing,
        reason = "filters are of order 10 or 16 and every array holds 16 (17 for the indices)"
    )]
    pub(super) fn decode(&self, indices: &[i32; 17]) -> [i16; MAX_ORDER] {
        let order = self.order;
        let first = usize::try_from(indices[0]).unwrap_or(0);
        let mut nlsf = [0i16; MAX_ORDER];
        let base = self.cb1_q8.get(first * order..).unwrap_or_default();
        for (n, &b) in nlsf.iter_mut().zip(base).take(order) {
            *n = (i16::from(b)) << 7;
        }
        let (_, pred) = self.unpack(first);
        // The residual, predicted backwards from the last coefficient.
        let mut res = [0i32; MAX_ORDER];
        let mut out = 0i32;
        for i in (0..order).rev() {
            let p = smulbb(out, i32::from(pred[i])) >> 8;
            out = indices[i + 1] << 10;
            if out > 0 {
                out -= 102;
            } else if out < 0 {
                out += 102;
            }
            out = smlawb(p, out, self.quant_step_q16);
            res[i] = out;
        }
        let weights = laroia(&nlsf, order);
        for i in 0..order {
            let w = sqrt_approx(i32::from(weights[i]) << 16);
            let v = i32::from(nlsf[i]) + ((res[i] << 14) / w.max(1));
            nlsf[i] = v.clamp(0, 32767) as i16;
        }
        stabilize(&mut nlsf, self.delta_min, order);
        nlsf
    }
}

/// Laroia's weights for the coefficients (`silk_NLSF_VQ_weights_laroia`), in Q2.
#[expect(
    clippy::indexing_slicing,
    reason = "filters are of order 10 or 16 and every array holds 16 (17 for the indices)"
)]
fn laroia(nlsf: &[i16; MAX_ORDER], d: usize) -> [i16; MAX_ORDER] {
    let mut w = [0i16; MAX_ORDER];
    let inv = |x: i32| (1 << 17) / x.max(1);
    let at = |i: usize| i32::from(nlsf.get(i).copied().unwrap_or(0));
    let mut t1 = inv(at(0));
    let mut t2 = inv(at(1) - at(0));
    w[0] = (t1 + t2).min(32767) as i16;
    let mut k = 1;
    while k + 1 < d {
        t1 = inv(at(k + 1) - at(k));
        w[k] = (t1 + t2).min(32767) as i16;
        t2 = inv(at(k + 2) - at(k + 1));
        w[k + 1] = (t1 + t2).min(32767) as i16;
        k += 2;
    }
    t1 = inv((1 << 15) - at(d - 1));
    w[d - 1] = (t1 + t2).min(32767) as i16;
    w
}

/// Pushes the coefficients apart to at least `delta` (`silk_NLSF_stabilize`).
#[expect(
    clippy::indexing_slicing,
    reason = "filters are of order 10 or 16 and every array holds 16 (17 for the indices)"
)]
fn stabilize(nlsf: &mut [i16; MAX_ORDER], delta: &[i16], l: usize) {
    let dm = |i: usize| i32::from(delta.get(i).copied().unwrap_or(0));
    for _ in 0..20 {
        let mut min_diff = i32::from(nlsf[0]) - dm(0);
        let mut at = 0;
        for i in 1..l {
            let diff = i32::from(nlsf[i]) - (i32::from(nlsf[i - 1]) + dm(i));
            if diff < min_diff {
                min_diff = diff;
                at = i;
            }
        }
        let diff = (1 << 15) - (i32::from(nlsf[l - 1]) + dm(l));
        if diff < min_diff {
            min_diff = diff;
            at = l;
        }
        if min_diff >= 0 {
            return;
        }
        if at == 0 {
            nlsf[0] = dm(0) as i16;
        } else if at == l {
            nlsf[l - 1] = ((1 << 15) - dm(l)) as i16;
        } else {
            let min_center: i32 = (0..at).map(dm).sum::<i32>() + (dm(at) >> 1);
            let max_center = (1 << 15) - ((at + 1)..=l).map(dm).sum::<i32>() - (dm(at) >> 1);
            let center = rshift_round(i32::from(nlsf[at - 1]) + i32::from(nlsf[at]), 1);
            let center = if min_center > max_center {
                center.clamp(max_center, min_center)
            } else {
                center.clamp(min_center, max_center)
            };
            nlsf[at - 1] = (center - (dm(at) >> 1)) as i16;
            nlsf[at] = (i32::from(nlsf[at - 1]) + dm(at)) as i16;
        }
    }
    // Twenty passes weren't enough: sort, then force the spacing from both ends.
    nlsf[..l].sort_unstable();
    nlsf[0] = i32::from(nlsf[0]).max(dm(0)) as i16;
    for i in 1..l {
        // RFC 8251, section 7: the sum saturates so it can't wrap.
        let floor = (i32::from(nlsf[i - 1]) + dm(i)).min(i32::from(i16::MAX));
        nlsf[i] = i32::from(nlsf[i]).max(floor) as i16;
    }
    nlsf[l - 1] = i32::from(nlsf[l - 1]).min((1 << 15) - dm(l)) as i16;
    for i in (0..l - 1).rev() {
        nlsf[i] = i32::from(nlsf[i]).min(i32::from(nlsf[i + 1]) - dm(i + 1)) as i16;
    }
}

/// One of the two polynomials of the filter (`silk_NLSF2A_find_poly`), in Q16.
#[expect(
    clippy::indexing_slicing,
    reason = "filters are of order 10 or 16 and every array holds 16 (17 for the indices)"
)]
fn find_poly(out: &mut [i32; MAX_ORDER / 2 + 1], c: &[i32; MAX_ORDER], dd: usize) {
    out[0] = 1 << 16;
    out[1] = -c[0];
    for k in 1..dd {
        let f = c[2 * k];
        out[k + 1] = (out[k - 1] << 1)
            .wrapping_sub(rshift_round64(i64::from(f) * i64::from(out[k]), 16) as i32);
        for n in (2..=k).rev() {
            out[n] = out[n].wrapping_add(
                out[n - 2]
                    .wrapping_sub(rshift_round64(i64::from(f) * i64::from(out[n - 1]), 16) as i32),
            );
        }
        out[1] = out[1].wrapping_sub(f);
    }
}

/// Bandwidth expansion of `ar` by `chirp` in Q16 (`silk_bwexpander_32`).
fn bwexpand32(ar: &mut [i32], mut chirp: i32) {
    let minus_one = chirp - 65536;
    let last = ar.len().saturating_sub(1);
    for (i, a) in ar.iter_mut().enumerate() {
        *a = smulww(chirp, *a);
        if i < last {
            chirp += rshift_round(chirp.wrapping_mul(minus_one), 16);
        }
    }
}

/// Bandwidth expansion of `ar` by `chirp` in Q16 (`silk_bwexpander`).
pub(super) fn bwexpand(ar: &mut [i16], mut chirp: i32) {
    let minus_one = chirp - 65536;
    let last = ar.len().saturating_sub(1);
    for (i, a) in ar.iter_mut().enumerate() {
        *a = rshift_round(chirp.wrapping_mul(i32::from(*a)), 16) as i16;
        if i < last {
            chirp += rshift_round(chirp.wrapping_mul(minus_one), 16);
        }
    }
}

/// The prediction filter in Q12 for line spectral frequencies `nlsf` of order `d`, made stable
/// (`silk_NLSF2A`).
#[expect(
    clippy::indexing_slicing,
    reason = "filters are of order 10 or 16 and every array holds 16 (17 for the indices)"
)]
pub(super) fn to_lpc(nlsf: &[i16; MAX_ORDER], d: usize) -> [i16; MAX_ORDER] {
    const ORDER16: [usize; 16] = [0, 15, 8, 7, 4, 11, 12, 3, 2, 13, 10, 5, 6, 9, 14, 1];
    const ORDER10: [usize; 10] = [0, 9, 6, 3, 4, 5, 8, 1, 2, 7];
    let ordering: &[usize] = if d == 16 { &ORDER16 } else { &ORDER10 };
    let mut cos = [0i32; MAX_ORDER];
    for (&n, &o) in nlsf.iter().zip(ordering) {
        let n = i32::from(n);
        let f_int = n >> 8;
        let f_frac = n - (f_int << 8);
        let table = |i: i32| i32::from(LSF_COS_Q12.get(i as usize).copied().unwrap_or(0));
        let c = table(f_int);
        let delta = table(f_int + 1) - c;
        if let Some(slot) = cos.get_mut(o) {
            *slot = rshift_round((c << 8) + delta * f_frac, 4);
        }
    }
    let dd = d / 2;
    let mut p = [0i32; MAX_ORDER / 2 + 1];
    let mut q = [0i32; MAX_ORDER / 2 + 1];
    find_poly(&mut p, &cos, dd);
    let mut odd = [0i32; MAX_ORDER];
    for (o, c) in odd.iter_mut().zip(cos.iter().skip(1)) {
        *o = *c;
    }
    find_poly(&mut q, &odd, dd);
    let mut a32 = [0i32; MAX_ORDER];
    for k in 0..dd {
        let pt = p[k + 1].wrapping_add(p[k]);
        let qt = q[k + 1].wrapping_sub(q[k]);
        a32[k] = (-qt).wrapping_sub(pt);
        a32[d - k - 1] = qt.wrapping_sub(pt);
    }
    let a32 = &mut a32[..d];
    let mut i = 0;
    while i < 10 {
        let (idx, maxabs) = a32
            .iter()
            .enumerate()
            .map(|(k, a)| (k, a.wrapping_abs()))
            .fold((0, 0), |best, cur| if cur.1 > best.1 { cur } else { best });
        let maxabs = rshift_round(maxabs, 5);
        if maxabs <= i32::from(i16::MAX) {
            break;
        }
        let maxabs = maxabs.min(163_838);
        let sc =
            65470 - ((maxabs - i32::from(i16::MAX)) << 14) / ((maxabs * (idx as i32 + 1)) >> 2);
        bwexpand32(a32, sc);
        i += 1;
    }
    let mut a = [0i16; MAX_ORDER];
    if i == 10 {
        for (q12, a32) in a.iter_mut().zip(a32.iter_mut()) {
            *q12 = sat16(rshift_round(*a32, 5));
            *a32 = i32::from(*q12) << 5;
        }
    } else {
        for (q12, a32) in a.iter_mut().zip(a32.iter()) {
            *q12 = rshift_round(*a32, 5) as i16;
        }
    }
    for i in 0..16 {
        if inverse_pred_gain(&a[..d]) >= 107_374 {
            break;
        }
        bwexpand32(a32, 65536 - (2 << i));
        for (q12, a32) in a.iter_mut().zip(a32.iter()) {
            *q12 = rshift_round(*a32, 5) as i16;
        }
    }
    a
}

/// The inverse of the filter's prediction gain in Q30, or 0 if it is unstable
/// (`silk_LPC_inverse_pred_gain`).
#[expect(
    clippy::indexing_slicing,
    reason = "filters are of order 10 or 16 and every array holds 16 (17 for the indices)"
)]
pub(super) fn inverse_pred_gain(a_q12: &[i16]) -> i32 {
    const A_LIMIT: i32 = 16_773_022;
    let order = a_q12.len();
    let mut a = [[0i32; MAX_ORDER]; 2];
    let dc: i32 = a_q12.iter().map(|&v| i32::from(v)).sum();
    if dc >= 4096 {
        return 0;
    }
    for (x, &v) in a[order & 1].iter_mut().zip(a_q12) {
        *x = i32::from(v) << 12;
    }
    let mut cur = order & 1;
    let mut inv_gain = 1i32 << 30;
    let frac = |a: i32, b: i32, q: u32| rshift_round64(i64::from(a) * i64::from(b), q);
    for k in (1..order).rev() {
        let ak = a[cur][k];
        if !(-A_LIMIT..=A_LIMIT).contains(&ak) {
            return 0;
        }
        let rc_q31 = -(ak << 7);
        let rc_mult1 = (1 << 30) - smmul(rc_q31, rc_q31);
        let mult2q = 32 - clz32(rc_mult1.wrapping_abs());
        let rc_mult2 = inverse32_var_q(rc_mult1, mult2q + 30);
        inv_gain = smmul(inv_gain, rc_mult1) << 2;
        let old = a[cur];
        let next = k & 1;
        for n in 0..k {
            // RFC 8251, section 6: a value past 32 bits makes the filter unstable.
            let tmp = old[n].saturating_sub(frac(old[k - n - 1], rc_q31, 31) as i32);
            let v = frac(tmp, rc_mult2, mult2q as u32);
            let Ok(v) = i32::try_from(v) else {
                return 0;
            };
            a[next][n] = v;
        }
        cur = next;
    }
    let a0 = a[cur][0];
    if !(-A_LIMIT..=A_LIMIT).contains(&a0) {
        return 0;
    }
    let rc_q31 = -(a0 << 7);
    let rc_mult1 = (1 << 30) - smmul(rc_q31, rc_q31);
    smmul(inv_gain, rc_mult1) << 2
}

#[cfg(test)]
mod tests;
