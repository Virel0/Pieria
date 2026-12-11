//! Subtitles burned into HDR pictures (BT.2100's PQ or HLG, BT.2020's primaries and matrix).
//! Their colours are SDR display R'G'B', as for SDR pictures, placed so that SDR's full signal
//! lands at BT.2408's HDR reference white ([`REFERENCE_WHITE`]): display light by BT.1886's
//! EOTF, BT.709's primaries turned into BT.2020's in linear light, then PQ's inverse EOTF, or
//! HLG's inverse OOTF for BT.2100's reference display and its OETF. Worked out here in 64-bit
//! floats, for the composite shader's constants and (in tests) the CPU's reference
//! (docs/decisions/gpu-burn-in.md).

use super::{Coding, rows};
#[cfg(test)]
use crate::picture::colour::pq_inverse;
use crate::picture::colour::{ASSUMED_PEAK, bt709_to_bt2020, hlg_gamma, inverse, multiply};
use crate::picture::{Layout, Matrix, Transfer};

/// BT.2408's HDR reference white, in cd/m2: where a subtitle's white goes in a PQ or HLG
/// picture. That is a PQ signal of about 0.58, and an HLG signal of about 0.75 (BT.2408's
/// reference level, for BT.2100's reference display of 1,000 cd/m2).
pub const REFERENCE_WHITE: f64 = 203.0;

/// The exponent of BT.1886's EOTF with a black of 0, which turns SDR R'G'B' into display
/// light: the inverse of tone mapping's last step, so a colour below its knee keeps its light.
/// `composite.comp` has it too.
#[cfg(test)]
pub(crate) const SDR_GAMMA: f64 = 2.4;

/// HLG's OETF constant a (BT.2100 table 5); b is 1 - 4a and c is 0.5 - a ln(4a).
#[cfg(test)]
const HLG_A: f64 = 0.178_832_77;

/// What the composite shader is made for: how bitmaps' colours are coded, and the output's
/// transfer where it is HDR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    /// How a script meant its colours (for SDR output, the codes they take).
    pub(crate) coding: Coding,
    /// The output's transfer, PQ or HLG; `None` for SDR output.
    pub(crate) hdr: Option<Transfer>,
}

/// The display R'G'B' that SDR colours coded as `coding` says show as on BT.709 video, as
/// rows of R', G' and B' coefficients and an offset: the codes of `coding` read back with
/// BT.709's matrix in the range `coding` names (narrow for `TV.*`, full for `PC.*`), at the
/// output's depth. This is the script's `YCbCr Matrix` rule carried over to HDR pictures,
/// whose Y'CbCr isn't SDR's: only the matrix moves colours, so white stays white and black
/// black whatever the output's range, and `YCbCr Matrix: None` (BT.709) leaves colours as
/// they are. The result may leave 0 to 1 (BT.601's codes of saturated colours read with
/// BT.709's matrix); it is clamped there, as an SDR display would show it.
pub(crate) fn adjustment(output: &Layout, coding: Coding) -> [[f64; 4]; 3] {
    let reference = Coding {
        matrix: Matrix::Bt709,
        full_range: coding.full_range,
    };
    let coded = rows(output, coding);
    let read = rows(output, reference);
    let three = |r: [[f64; 4]; 3]| r.map(|[a, b, c, _]| [a, b, c]);
    let back = inverse(&three(read));
    let matrix = multiply(&back, &three(coded));
    let [c0, c1, c2] = coded.map(|r| r[3]);
    let [r0, r1, r2] = read.map(|r| r[3]);
    let shift = [c0 - r0, c1 - r1, c2 - r2];
    let mut out = [[0.0; 4]; 3];
    for ((row, [m0, m1, m2]), b) in out.iter_mut().zip(matrix).zip(back) {
        let offset = b.iter().zip(shift).map(|(x, s)| x * s).sum();
        *row = [m0, m1, m2, offset];
    }
    out
}

/// Linear BT.709 RGB of an SDR display (1 its white) as BT.2020 light where 1 is the
/// transfer's peak: 10,000 cd/m2 for PQ, BT.2100's reference display of [`ASSUMED_PEAK`] for
/// HLG.
pub(crate) fn to_light(transfer: Transfer) -> [[f64; 3]; 3] {
    let peak = match transfer {
        Transfer::Pq => 10_000.0,
        Transfer::Hlg => ASSUMED_PEAK,
    };
    bt709_to_bt2020().map(|row| row.map(|v| v * REFERENCE_WHITE / peak))
}

/// HLG's OETF: scene light from 0 to 1 as an HLG value.
#[cfg(test)]
pub(crate) fn hlg_oetf(e: f64) -> f64 {
    let b = 1.0 - 4.0 * HLG_A;
    let c = 0.5 - HLG_A * (4.0 * HLG_A).ln();
    if e <= 1.0 / 12.0 {
        (3.0 * e.max(0.0)).sqrt()
    } else {
        HLG_A * (12.0 * e - b).ln() + c
    }
}

/// The HDR signal (BT.2020 R'G'B', each 0 to 1) of SDR display R'G'B' `rgb` (each 0 to 1):
/// BT.1886's EOTF, then [`to_light`], then PQ's inverse EOTF; or for HLG, BT.2100's inverse
/// OOTF for its reference display (luminance Yd, scene light Fd Yd^((1 - gamma) / gamma), its
/// system gamma 1.2) and the OETF.
#[cfg(test)]
pub(crate) fn signal(transfer: Transfer, rgb: [f64; 3]) -> [f64; 3] {
    let linear = rgb.map(|v| v.clamp(0.0, 1.0).powf(SDR_GAMMA));
    let light = to_light(transfer).map(|row| row.iter().zip(linear).map(|(m, l)| m * l).sum());
    match transfer {
        Transfer::Pq => light.map(pq_inverse),
        Transfer::Hlg => {
            let [kr, kg, kb] = luminance();
            let y = kr * light[0] + kg * light[1] + kb * light[2];
            if y <= 0.0 {
                return [0.0; 3];
            }
            let gamma = hlg_gamma(ASSUMED_PEAK);
            let gain = y.powf((1.0 - gamma) / gamma);
            light.map(|l| hlg_oetf(l * gain))
        }
    }
}

/// BT.2020's luminance coefficients of R, G and B.
pub(crate) fn luminance() -> [f64; 3] {
    let [kr, kb] = Matrix::Bt2020.coefficients();
    [kr, 1.0 - kr - kb, kb]
}

/// The composite shader's constants past the rows (`constant_id` 12 to 37) for `target` and
/// pictures of `output`: whether the output is HDR and which transfer (0 SDR, 1 PQ, 2 HLG),
/// [`adjustment`]'s rows, [`to_light`]'s, HLG's system gamma and BT.2020's luminance
/// coefficients, each a 32-bit value.
pub(crate) fn constants(output: &Layout, target: Target) -> Vec<u32> {
    let mode = match target.hdr {
        None => 0,
        Some(Transfer::Pq) => 1,
        Some(Transfer::Hlg) => 2,
    };
    let transfer = target.hdr.unwrap_or(Transfer::Pq);
    let floats = adjustment(output, target.coding)
        .into_iter()
        .flatten()
        .chain(to_light(transfer).into_iter().flatten())
        .chain([hlg_gamma(ASSUMED_PEAK)])
        .chain(luminance());
    std::iter::once(mode)
        .chain(floats.map(|f| (f as f32).to_bits()))
        .collect()
}

#[cfg(test)]
mod tests;
