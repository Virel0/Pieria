//! Coding the restoration units (5.11.57, 5.11.58): which filter each unit uses and its
//! coefficients, each coded against the one the plane's last unit of the same filter used, as
//! `decode_signed_subexp_with_ref_bool` reads them; and the bits that takes.

use super::sgr::params;
use super::{Unit, kind};
use crate::ec::SymbolWriter;
use crate::tables::{
    SGRPROJ_XQD_MAX, SGRPROJ_XQD_MID, SGRPROJ_XQD_MIN, WIENER_TAPS_K, WIENER_TAPS_MAX,
    WIENER_TAPS_MID, WIENER_TAPS_MIN,
};

/// `SGRPROJ_PARAMS_BITS`.
const SGR_SET_BITS: u32 = 4;
/// `SGRPROJ_PRJ_SUBEXP_K`.
const SGR_SUBEXP_K: u32 = 4;

/// What a plane's last coded units left: `RefLrWiener[ plane ]` and `RefSgrXqd[ plane ]`,
/// set at the start of the tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refs {
    /// `RefLrWiener[ plane ][ pass ]`.
    pub(crate) wiener: [[i32; 3]; 2],
    /// `RefSgrXqd[ plane ]`.
    pub(crate) sgr: [i32; 2],
}

impl Default for Refs {
    fn default() -> Self {
        Self {
            wiener: [WIENER_TAPS_MID; 2],
            sgr: SGRPROJ_XQD_MID,
        }
    }
}

/// Bits out, or counted: the writer codes them, a count only adds them up.
pub(crate) trait Bits {
    /// `L( n )`: `value`'s low `n` bits at even odds.
    fn literal(&mut self, n: u32, value: u32);
}

impl Bits for SymbolWriter {
    fn literal(&mut self, n: u32, value: u32) {
        SymbolWriter::literal(self, n, value);
    }
}

impl Bits for u32 {
    fn literal(&mut self, n: u32, _: u32) {
        *self += n;
    }
}

/// `NS( n )` (4.10.10) of `v`, below `n`.
fn ns(out: &mut impl Bits, n: u32, v: u32) {
    let w = 32 - n.leading_zeros();
    let m = (1 << w) - n;
    if v < m {
        out.literal(w - 1, v);
    } else {
        let t = v + m;
        out.literal(w - 1, t >> 1);
        out.literal(1, t & 1);
    }
}

/// The inverse of `decode_subexp_bool( numSyms, k )`: `v`, below `num_syms`.
fn subexp(out: &mut impl Bits, num_syms: u32, k: u32, v: u32) {
    let (mut i, mut mk) = (0u32, 0u32);
    loop {
        let b2 = if i > 0 { k + i - 1 } else { k };
        let a = 1 << b2;
        if num_syms <= mk + 3 * a {
            ns(out, num_syms - mk, v - mk);
            return;
        }
        let more = v >= mk + a;
        out.literal(1, u32::from(more));
        if !more {
            out.literal(b2, v - mk);
            return;
        }
        i += 1;
        mk += a;
    }
}

/// The inverse of `inverse_recenter( r, v )`.
fn recenter(r: u32, x: u32) -> u32 {
    if x > 2 * r {
        x
    } else if x >= r {
        2 * (x - r)
    } else {
        2 * (r - x) - 1
    }
}

/// The inverse of `decode_signed_subexp_with_ref_bool( low, high, k, r )`: `x`, from `low` to
/// `high - 1`, against the reference `r` in the same range.
pub(crate) fn signed_subexp(out: &mut impl Bits, (low, high): (i32, i32), k: u32, r: i32, x: i32) {
    let mx = (high - low) as u32;
    let (r, x) = ((r - low) as u32, (x - low) as u32);
    let v = if r << 1 <= mx {
        recenter(r, x)
    } else {
        recenter(mx - 1 - r, mx - 1 - x)
    };
    subexp(out, mx, k, v);
}

/// The coefficients of `unit` after its type (5.11.58), against `refs`, which take its values.
pub(crate) fn coefficients(out: &mut impl Bits, unit: Unit, chroma: bool, refs: &mut Refs) {
    match unit {
        Unit::None => {}
        Unit::Wiener(coeffs) => {
            for (pass, c) in coeffs.iter().enumerate() {
                for j in usize::from(chroma)..3 {
                    let range = (
                        WIENER_TAPS_MIN.get(j).copied().unwrap_or(0),
                        WIENER_TAPS_MAX.get(j).copied().unwrap_or(0) + 1,
                    );
                    let k = WIENER_TAPS_K.get(j).copied().unwrap_or(0);
                    let v = c.get(j).copied().unwrap_or(0);
                    if let Some(r) = refs.wiener.get_mut(pass).and_then(|p| p.get_mut(j)) {
                        signed_subexp(out, range, k, *r, v);
                        *r = v;
                    }
                }
            }
        }
        Unit::Sgr { set, xqd } => {
            out.literal(SGR_SET_BITS, set as u32);
            let [r0, _, r1, _] = params(set);
            for (i, radius) in [r0, r1].into_iter().enumerate() {
                let v = xqd.get(i).copied().unwrap_or(0);
                if radius != 0 {
                    let range = (
                        SGRPROJ_XQD_MIN.get(i).copied().unwrap_or(0),
                        SGRPROJ_XQD_MAX.get(i).copied().unwrap_or(0) + 1,
                    );
                    let r = refs.sgr.get(i).copied().unwrap_or(0);
                    signed_subexp(out, range, SGR_SUBEXP_K, r, v);
                }
                if let Some(r) = refs.sgr.get_mut(i) {
                    *r = v;
                }
            }
        }
    }
}

/// The symbol saying which filter `unit` uses in a plane of `frame_kind` (`use_wiener`,
/// `use_sgrproj` or `restoration_type`).
pub(crate) fn unit_symbol(frame_kind: u8, unit: Unit) -> usize {
    let own = match unit {
        Unit::None => kind::NONE,
        Unit::Wiener(_) => kind::WIENER,
        Unit::Sgr { .. } => kind::SGRPROJ,
    };
    if frame_kind == kind::SWITCHABLE {
        usize::from(own)
    } else {
        usize::from(own != kind::NONE)
    }
}

#[cfg(test)]
mod tests;
