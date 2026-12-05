//! SILK's fixed-point arithmetic, as RFC 6716's reference decoder defines its macros
//! (`SigProc_FIX.h`, `macros.h`, `Inlines.h`): the decoder's output depends on every rounding
//! of these, so each is copied as it is. Where the reference lets 32-bit sums wrap, these wrap.

/// `a * b` of the low 16 bits of each (`silk_SMULBB`).
#[inline]
pub(super) fn smulbb(a: i32, b: i32) -> i32 {
    i32::from(a as i16) * i32::from(b as i16)
}

/// `a + smulbb(b, c)` (`silk_SMLABB`).
#[inline]
pub(super) fn smlabb(a: i32, b: i32, c: i32) -> i32 {
    a.wrapping_add(smulbb(b, c))
}

/// `(a * low 16 bits of b) >> 16` (`silk_SMULWB`).
#[inline]
pub(super) fn smulwb(a: i32, b: i32) -> i32 {
    let b = i32::from(b as i16);
    (a >> 16)
        .wrapping_mul(b)
        .wrapping_add(((a & 0xffff).wrapping_mul(b)) >> 16)
}

/// `a + smulwb(b, c)` (`silk_SMLAWB`).
#[inline]
pub(super) fn smlawb(a: i32, b: i32, c: i32) -> i32 {
    a.wrapping_add(smulwb(b, c))
}

/// `(a * b) >> 16` in 32 bits (`silk_SMULWW`).
#[inline]
pub(super) fn smulww(a: i32, b: i32) -> i32 {
    smulwb(a, b).wrapping_add(a.wrapping_mul(rshift_round(b, 16)))
}

/// `a + smulww(b, c)` (`silk_SMLAWW`).
#[inline]
pub(super) fn smlaww(a: i32, b: i32, c: i32) -> i32 {
    a.wrapping_add(smulww(b, c))
}

/// The top 32 bits of `a * b` (`silk_SMMUL`).
#[inline]
pub(super) fn smmul(a: i32, b: i32) -> i32 {
    ((i64::from(a) * i64::from(b)) >> 32) as i32
}

/// `a >> shift`, rounded (`silk_RSHIFT_ROUND`); `shift` is at least 1.
#[inline]
pub(super) fn rshift_round(a: i32, shift: u32) -> i32 {
    if shift == 1 {
        (a >> 1) + (a & 1)
    } else {
        ((a >> (shift - 1)) + 1) >> 1
    }
}

/// `a >> shift`, rounded, in 64 bits (`silk_RSHIFT_ROUND64`).
#[inline]
pub(super) fn rshift_round64(a: i64, shift: u32) -> i64 {
    if shift == 1 {
        (a >> 1) + (a & 1)
    } else {
        ((a >> (shift - 1)) + 1) >> 1
    }
}

/// `a` limited to 16 bits (`silk_SAT16`).
#[inline]
pub(super) fn sat16(a: i32) -> i16 {
    a.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

/// `a` shifted left, limited first so it fits (`silk_LSHIFT_SAT32`).
#[inline]
pub(super) fn lshift_sat32(a: i32, shift: u32) -> i32 {
    a.clamp(i32::MIN >> shift, i32::MAX >> shift) << shift
}

/// Leading zeros of `a` as a 32-bit number (`silk_CLZ32`).
#[inline]
pub(super) fn clz32(a: i32) -> i32 {
    a.leading_zeros() as i32
}

/// Leading zeros of `a` and the 7 bits after the leading one (`silk_CLZ_FRAC`).
fn clz_frac(a: i32) -> (i32, i32) {
    let lz = clz32(a);
    let rot = 24 - lz;
    let x = a as u32;
    let r = if rot >= 0 {
        x.rotate_right(rot as u32)
    } else {
        x.rotate_left((-rot) as u32)
    };
    (lz, (r & 0x7f) as i32)
}

/// An approximation of the square root (`silk_SQRT_APPROX`).
pub(super) fn sqrt_approx(x: i32) -> i32 {
    if x <= 0 {
        return 0;
    }
    let (lz, frac) = clz_frac(x);
    let mut y = if lz & 1 != 0 { 32768 } else { 46214 };
    y >>= lz >> 1;
    smlawb(y, y, smulbb(213, frac))
}

/// `a / b` in Q`q` (`silk_DIV32_varQ`).
pub(super) fn div32_var_q(a: i32, b: i32, q: i32) -> i32 {
    let a_headrm = clz32(a.wrapping_abs()) - 1;
    let a_nrm = a.wrapping_shl(a_headrm as u32);
    let b_headrm = clz32(b.wrapping_abs()) - 1;
    let b_nrm = b.wrapping_shl(b_headrm as u32);
    let divisor = b_nrm >> 16;
    let b_inv = if divisor == 0 {
        i32::MAX
    } else {
        (i32::MAX >> 2) / divisor
    };
    let mut result = smulwb(a_nrm, b_inv);
    let a_nrm = a_nrm.wrapping_sub(smmul(b_nrm, result).wrapping_shl(3));
    result = smlawb(result, a_nrm, b_inv);
    let lshift = 29 + a_headrm - b_headrm - q;
    if lshift < 0 {
        lshift_sat32(result, (-lshift) as u32)
    } else if lshift < 32 {
        result >> lshift
    } else {
        0
    }
}

/// `1 / b` in Q`q` (`silk_INVERSE32_varQ`).
pub(super) fn inverse32_var_q(b: i32, q: i32) -> i32 {
    let b_headrm = clz32(b.wrapping_abs()) - 1;
    let b_nrm = b.wrapping_shl(b_headrm as u32);
    let divisor = b_nrm >> 16;
    let b_inv = if divisor == 0 {
        i32::MAX
    } else {
        (i32::MAX >> 2) / divisor
    };
    let mut result = b_inv.wrapping_shl(16);
    let err = ((1 << 29) - smulwb(b_nrm, b_inv)).wrapping_shl(3);
    result = smlaww(result, err, b_inv);
    let lshift = 61 - b_headrm - q;
    if lshift <= 0 {
        lshift_sat32(result, (-lshift) as u32)
    } else if lshift < 32 {
        result >> lshift
    } else {
        0
    }
}

/// 2 to the power `log / 128` (`silk_log2lin`).
pub(super) fn log2lin(log_q7: i32) -> i32 {
    if log_q7 < 0 {
        return 0;
    }
    // Callers keep `log_q7` below 3968, so the shift is at most 30.
    let out = 1i32 << (log_q7 >> 7).min(30);
    let frac = log_q7 & 0x7f;
    let poly = smlawb(frac, smulbb(frac, 128 - frac), -174);
    if log_q7 < 2048 {
        out.wrapping_add(out.wrapping_mul(poly) >> 7)
    } else {
        out.wrapping_add((out >> 7).wrapping_mul(poly))
    }
}

/// The next value of SILK's random generator (`silk_RAND`).
#[inline]
pub(super) fn rand(seed: i32) -> i32 {
    907_633_515i32.wrapping_add(seed.wrapping_mul(196_314_165))
}

#[cfg(test)]
mod tests;
