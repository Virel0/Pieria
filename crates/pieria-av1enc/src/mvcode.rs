//! Coding a motion vector difference: `read_mv( )` and `read_mv_component( )` (5.11.31,
//! 5.11.32) in reverse, with `MvCtx` 0 and `force_integer_mv` 0. Without
//! `allow_high_precision_mv` a component's lowest bit is implied, so differences are even.

use pieria_core::Error;

use crate::cdf::{MvCdfs, at};
use crate::ec::SymbolWriter;
use crate::frame::Mv;

/// `CLASS0_SIZE`.
const CLASS0_SIZE: u32 = 2;
/// `MV_CLASSES`: magnitudes of up to `CLASS0_SIZE << (MV_CLASSES + 2)` can be coded.
const MV_CLASSES: u32 = 11;

/// `mv_joint` for `diff`: which components are not zero.
fn joint(diff: Mv) -> usize {
    usize::from(diff[1] != 0) | (usize::from(diff[0] != 0) << 1)
}

/// The class, then the integer offset, fraction and high precision bit of a magnitude less one.
fn split(m: u32) -> (u32, u32, u32, u32) {
    let class = if m < 16 {
        0
    } else {
        31 - (m >> 3).leading_zeros()
    };
    let offset = if class == 0 {
        m >> 3
    } else {
        (m - (CLASS0_SIZE << (class + 2))) >> 3
    };
    (class, offset, (m >> 1) & 3, m & 1)
}

/// Whether a difference component `v` can be coded: within `MV_CLASSES`' reach, and even
/// without high precision.
pub(crate) fn codable(v: i32, allow_hp: bool) -> bool {
    let m = v.unsigned_abs();
    m < CLASS0_SIZE << (MV_CLASSES + 2) && (allow_hp || m.is_multiple_of(2))
}

/// Writes the difference `diff` (`diffMv`), each component [`codable`].
pub(crate) fn write(
    w: &mut SymbolWriter,
    cdfs: &mut MvCdfs,
    diff: Mv,
    allow_hp: bool,
) -> Result<(), Error> {
    w.symbol(joint(diff), &mut cdfs.joint);
    for comp in 0..2 {
        let v = diff.get(comp).copied().unwrap_or(0);
        if v != 0 {
            component(w, cdfs, comp, v, allow_hp)?;
        }
    }
    Ok(())
}

fn component(
    w: &mut SymbolWriter,
    cdfs: &mut MvCdfs,
    comp: usize,
    v: i32,
    allow_hp: bool,
) -> Result<(), Error> {
    if !codable(v, allow_hp) {
        return Err(Error::Invalid {
            at: 0,
            what: "AV1 encoder: a motion vector difference out of range",
        });
    }
    let (class, offset, fr, hp) = split(v.unsigned_abs() - 1);
    w.symbol(usize::from(v < 0), at(&mut cdfs.sign, comp, 3)?);
    w.symbol(class as usize, at(&mut cdfs.class, comp, 12)?);
    if class == 0 {
        w.symbol(offset as usize, at(&mut cdfs.class0_bit, comp, 3)?);
        let cdf = at(&mut cdfs.class0_fr, comp * 2 + offset as usize, 5)?;
        w.symbol(fr as usize, cdf);
        if allow_hp {
            w.symbol(hp as usize, at(&mut cdfs.class0_hp, comp, 3)?);
        }
    } else {
        for i in 0..class {
            let cdf = at(&mut cdfs.bit, comp * 10 + i as usize, 3)?;
            w.symbol(((offset >> i) & 1) as usize, cdf);
        }
        w.symbol(fr as usize, at(&mut cdfs.fr, comp, 5)?);
        if allow_hp {
            w.symbol(hp as usize, at(&mut cdfs.hp, comp, 3)?);
        }
    }
    Ok(())
}

/// A guess at the bits `diff` takes, for the search: the joint, and per component a sign, a
/// class, its offset bits and the fraction.
pub(crate) fn estimate_bits(diff: Mv) -> f64 {
    let mut bits = 2.0;
    for v in diff {
        if v != 0 {
            let (class, ..) = split(v.unsigned_abs() - 1);
            bits += 3.0 + 1.5 * f64::from(class) + 2.0;
        }
    }
    bits
}

#[cfg(test)]
mod tests;
