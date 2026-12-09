//! `global_motion_params( )` (AV1 specification 5.9.24 to 5.9.28, and 6.8.17), each parameter
//! coded as a difference from the primary reference frame's.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::super::bits::ns;
use super::{Context, FrameHeader, PRIMARY_REF_NONE};

/// `WARPEDMODEL_PREC_BITS`.
const WARPEDMODEL_PREC_BITS: u32 = 16;
/// `IDENTITY`, `TRANSLATION`, `ROTZOOM` and `AFFINE`.
const TRANSLATION: u8 = 1;
const ROTZOOM: u8 = 2;
const AFFINE: u8 = 3;

/// The global motion of each reference frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalMotion {
    /// `GmType`, by reference frame: 0 identity, 1 translation, 2 rotation and zoom, 3 affine.
    pub gm_type: [u8; 8],
    /// `gm_params`, by reference frame, with `WARPEDMODEL_PREC_BITS` fractional bits.
    pub gm_params: [[i32; 6]; 8],
}

impl Default for GlobalMotion {
    /// Every reference frame without motion: the identity.
    fn default() -> Self {
        Self {
            gm_type: [0; 8],
            gm_params: [IDENTITY_PARAMS; 8],
        }
    }
}

/// The parameters of the identity.
const IDENTITY_PARAMS: [i32; 6] = [
    0,
    0,
    1 << WARPEDMODEL_PREC_BITS,
    0,
    0,
    1 << WARPEDMODEL_PREC_BITS,
];

/// Reads `global_motion_params( )`, predicting each parameter from `PrevGmParams`: the primary
/// reference frame's, or the identity's.
pub(super) fn read(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    cx: &Context<'_>,
) -> Result<(), Error> {
    h.global_motion = GlobalMotion::default();
    if h.is_intra() {
        return Ok(());
    }
    let prev = if h.primary_ref_frame == PRIMARY_REF_NONE {
        [IDENTITY_PARAMS; 8]
    } else {
        let idx = h
            .ref_frame_idx
            .get(usize::from(h.primary_ref_frame))
            .copied()
            .unwrap_or(0);
        cx.refs.slot(idx).gm_params
    };
    let high_precision = h.allow_high_precision_mv;
    for ((kind, params), prev) in h
        .global_motion
        .gm_type
        .iter_mut()
        .zip(&mut h.global_motion.gm_params)
        .zip(&prev)
        .skip(1)
    {
        *kind = if !r.read_bit()? {
            0
        } else if r.read_bit()? {
            ROTZOOM
        } else if r.read_bit()? {
            TRANSLATION
        } else {
            AFFINE
        };
        let kind = *kind;
        let read = |r: &mut BitReader<'_>, idx: usize| param(r, kind, idx, prev, high_precision);
        if kind >= ROTZOOM {
            params[2] = read(r, 2)?;
            params[3] = read(r, 3)?;
            if kind == AFFINE {
                params[4] = read(r, 4)?;
                params[5] = read(r, 5)?;
            } else {
                params[4] = -params[3];
                params[5] = params[2];
            }
        }
        if kind >= TRANSLATION {
            params[0] = read(r, 0)?;
            params[1] = read(r, 1)?;
        }
    }
    Ok(())
}

/// `read_global_param( type, ref, idx )`.
fn param(
    r: &mut BitReader<'_>,
    kind: u8,
    idx: usize,
    prev: &[i32; 6],
    high_precision: bool,
) -> Result<i32, Error> {
    let (abs_bits, prec_bits) = match (idx < 2, kind == TRANSLATION) {
        (true, true) => {
            let low = u32::from(!high_precision);
            (9 - low, 3 - low)
        }
        (true, false) => (12, 6),
        (false, _) => (12, 15),
    };
    let prec_diff = WARPEDMODEL_PREC_BITS - prec_bits;
    let diagonal = idx % 3 == 2;
    let round = if diagonal {
        1i64 << WARPEDMODEL_PREC_BITS
    } else {
        0
    };
    let sub = if diagonal { 1i64 << prec_bits } else { 0 };
    let mx = 1i64 << abs_bits;
    let reference = (i64::from(prev.get(idx).copied().unwrap_or(0)) >> prec_diff) - sub;
    let value = signed_subexp_with_ref(r, -mx, mx + 1, reference)?;
    Ok(i32::try_from((value << prec_diff) + round).unwrap_or(0))
}

/// `decode_signed_subexp_with_ref( low, high, r )`.
fn signed_subexp_with_ref(
    r: &mut BitReader<'_>,
    low: i64,
    high: i64,
    reference: i64,
) -> Result<i64, Error> {
    let mx = high - low;
    let reference = reference - low;
    let v = subexp(r, mx)?;
    let x = if (reference << 1) <= mx {
        inverse_recenter(reference, v)
    } else {
        mx - 1 - inverse_recenter(mx - 1 - reference, v)
    };
    Ok(x + low)
}

/// `decode_subexp( numSyms )`.
fn subexp(r: &mut BitReader<'_>, num_syms: i64) -> Result<i64, Error> {
    let (mut i, mut mk, k) = (0u32, 0i64, 3u32);
    loop {
        let b2 = if i > 0 { k + i - 1 } else { k };
        let a = 1i64 << b2;
        if num_syms <= mk + 3 * a {
            let n = u32::try_from(num_syms - mk).unwrap_or(0);
            return Ok(i64::from(ns(r, n)?) + mk);
        }
        if r.read_bit()? {
            i += 1;
            mk += a;
        } else {
            return Ok(i64::try_from(r.read_bits(b2)?).unwrap_or(0) + mk);
        }
    }
}

/// `inverse_recenter( r, v )`.
fn inverse_recenter(r: i64, v: i64) -> i64 {
    if v > 2 * r {
        v
    } else if v & 1 == 1 {
        r - ((v + 1) >> 1)
    } else {
        r + (v >> 1)
    }
}
