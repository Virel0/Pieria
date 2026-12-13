//! Composed IPT-PQ-c2 as BT.2020, in 64-bit floats: the RPU's `YCCtoRGB` matrix and offsets
//! turn I, P and T into PQ-coded L'M'S'; SMPTE ST 2084's EOTF makes that linear; the RPU's
//! `RGBtoLMS` matrix takes the picture's linear trichromatic values to linear LMS, which for an
//! IPT picture means LMS with cross-talk to LMS without; the inverse of BT.2020's LMS matrix
//! makes that linear BT.2020 RGB, which ST 2084's inverse EOTF codes as PQ R'G'B' for BT.2020's
//! Y'CbCr.
//!
//! ETSI GS CCM 001 6.2.2 says `RGBtoLMS` converts "the linear trichromatic colour
//! representation (RGB, LMS) of the HDR output picture to the linear LMS colour
//! representation". BT.2020's LMS matrix is the one profile 8.1 RPUs carry, whose pictures are
//! RGB. Scales: `YCCtoRGB` in 1/8192 and `RGBtoLMS` in 1/16384 (6.2.2's defaults); a composed
//! sample of `b` bits taken as its code over `2^b - 1`, and each offset as a fraction of `2^b`
//! codes at 2^28. The scales, and the order of the two LMS matrices, were observed
//! (`docs/observations/dolby-vision-profile-5.md`).

use pieria_core::Error;
use pieria_headers::dolby_vision::rpu::Dm;

/// ST 2084's constants, as BT.2100 table 4 gives them.
const M1: f64 = 2610.0 / 16384.0;
const M2: f64 = 2523.0 / 4096.0 * 128.0;
const C1: f64 = 3424.0 / 4096.0;
const C2: f64 = 2413.0 / 4096.0 * 32.0;
const C3: f64 = 2392.0 / 4096.0 * 32.0;

/// BT.2020's KR and KB (BT.2020-2 table 4).
const KR: f64 = 0.2627;
const KB: f64 = 0.0593;

/// `signal_eotf` for PQ: what every RPU of a PQ profile 8.1 stream observed says
/// (`docs/observations/dolby-vision-profile-5.md`).
const PQ_EOTF: u16 = 65_535;
/// `signal_color_space` for IPT: CCM 6.2.2's table 6 code for an intensity and chroma
/// representation other than Y'CbCr.
const IPT: u8 = 2;

/// The scale of `YCCtoRGB_coef`.
const YCC_ONE: f64 = 8192.0;
/// The scale of `RGBtoLMS_coef`.
const LMS_ONE: f64 = 16384.0;
/// The scale of `YCCtoRGB_offset`, as a fraction of the signal's `2^b` codes.
const OFFSET_ONE: f64 = (1u32 << 28) as f64;

/// A 3 x 3 matrix, row by row.
pub type Matrix3 = [[f64; 3]; 3];

/// BT.2020 RGB to LMS, in 1/16384: the `RGBtoLMS` matrix profile 8.1 RPUs carry
/// (`docs/observations/dolby-vision-rpu.md`).
const BT2020_TO_LMS: [i16; 9] = [7222, 8771, 390, 2654, 12430, 1300, 0, 422, 15962];

/// ST 2084's EOTF: a PQ value from 0 to 1 as light, 1 being 10,000 cd/m2.
pub fn pq_eotf(e: f64) -> f64 {
    let p = e.clamp(0.0, 1.0).powf(1.0 / M2);
    ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// ST 2084's inverse EOTF: light, 1 being 10,000 cd/m2, as a PQ value from 0 to 1.
pub fn pq_inverse(y: f64) -> f64 {
    let p = y.clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * p) / (1.0 + C3 * p)).powf(M2)
}

/// What a [`Conversion`] is made of, for a processor that does it itself (the GPU pass).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConversionParts {
    /// `YCCtoRGB`, row by row.
    pub ycc: Matrix3,
    /// Each component's offset, in composed codes.
    pub offset: [f64; 3],
    /// One code, as a fraction: `1 / (2^b - 1)`.
    pub scale: f64,
    /// The RPU's `RGBtoLMS` followed by the inverse of BT.2020's LMS matrix, row by row.
    pub lms_to_rgb: Matrix3,
}

/// One RPU's colour conversion, from composed I, P and T codes to BT.2020.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conversion {
    ycc: Matrix3,
    offset: [f64; 3],
    scale: f64,
    lms_to_rgb: Matrix3,
}

impl Conversion {
    /// The conversion `dm` gives for a composed signal of `hdr_bits` bits (10 or 12). Only
    /// what profile 5 is is taken: a PQ signal (`signal_eotf` 65535, as every profile 8.1 RPU
    /// of a PQ stream observed says) in IPT (`signal_color_space` 2, CCM 6.2.2's table 6, as
    /// IPT-PQ-c2 isn't Y'CbCr). Anything else, such as an HLG or Y'CbCr RPU, is refused.
    pub fn new(dm: &Dm, hdr_bits: u8) -> Result<Self, Error> {
        let unsupported = |what| Err(Error::Unsupported { at: 0, what });
        if hdr_bits != 10 && hdr_bits != 12 {
            return unsupported("an HDR signal of other than 10 or 12 bits");
        }
        if dm.signal_eotf != PQ_EOTF {
            return unsupported("a signal transfer other than PQ");
        }
        if dm.signal_color_space != IPT {
            return unsupported("a signal colour space other than IPT");
        }
        let codes = f64::from(1u32 << hdr_bits);
        let to_rgb = inverse(&matrix(&BT2020_TO_LMS, LMS_ONE)).ok_or(Error::Invalid {
            at: 0,
            what: "BT.2020's LMS matrix taken as singular",
        })?;
        let to_lms = matrix(&dm.rgb_to_lms, LMS_ONE);
        let lms_to_rgb = product(&to_rgb, &to_lms);
        Ok(Self {
            ycc: matrix(&dm.ycc_to_rgb, YCC_ONE),
            offset: dm
                .ycc_to_rgb_offset
                .map(|o| f64::from(o) / OFFSET_ONE * codes),
            scale: 1.0 / (codes - 1.0),
            lms_to_rgb,
        })
    }

    /// Its parts.
    pub fn parts(&self) -> ConversionParts {
        ConversionParts {
            ycc: self.ycc,
            offset: self.offset,
            scale: self.scale,
            lms_to_rgb: self.lms_to_rgb,
        }
    }

    /// PQ-coded L'M'S' for composed I, P and T codes (P and T may be interpolated, so all
    /// three are floats).
    pub fn lms_pq(&self, ipt: [f64; 3]) -> [f64; 3] {
        let mut x = [0.0; 3];
        for ((out, code), offset) in x.iter_mut().zip(ipt).zip(self.offset) {
            *out = (code - offset) * self.scale;
        }
        self.ycc.map(|row| dot(row, x))
    }

    /// Linear BT.2020 RGB, 1 being 10,000 cd/m2, as the matrices give it: colours outside
    /// BT.2020 come out below 0.
    pub fn linear(&self, ipt: [f64; 3]) -> [f64; 3] {
        let trichromatic = self.lms_pq(ipt).map(pq_eotf);
        self.lms_to_rgb.map(|row| dot(row, trichromatic))
    }

    /// PQ-coded BT.2020 R'G'B', each from 0 to 1: the linear light clipped to BT.2020's gamut
    /// and ST 2084's range first.
    pub fn pq_rgb(&self, ipt: [f64; 3]) -> [f64; 3] {
        self.linear(ipt).map(pq_inverse)
    }

    /// BT.2020's non-constant-luminance E'Y, E'Cb and E'Cr of [`Conversion::pq_rgb`].
    pub fn ycbcr(&self, ipt: [f64; 3]) -> [f64; 3] {
        let [r, g, b] = self.pq_rgb(ipt);
        let y = KR * r + (1.0 - KR - KB) * g + KB * b;
        [
            y,
            (b - y) / (2.0 * (1.0 - KB)),
            (r - y) / (2.0 * (1.0 - KR)),
        ]
    }
}

/// The mastering display's luminance for HDR10, in cd/m2, from the display management data's
/// `source_max_PQ` and `source_min_PQ`: 12-bit PQ codes (CCM 6.2.2), each its code over 4095
/// through ST 2084's EOTF.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mastering {
    /// The peak, from `source_max_PQ`.
    pub peak: f64,
    /// The black, from `source_min_PQ`.
    pub black: f64,
}

impl Mastering {
    /// The mastering display `dm` gives.
    pub fn of(dm: &Dm) -> Self {
        let light = |code: u16| pq_eotf(f64::from(code.min(4095)) / 4095.0) * 10_000.0;
        Self {
            peak: light(dm.source_max_pq),
            black: light(dm.source_min_pq),
        }
    }
}

fn matrix(values: &[i16; 9], one: f64) -> Matrix3 {
    let v = values.map(|c| f64::from(c) / one);
    [[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]]
}

/// `a` times `b`.
fn product(a: &Matrix3, b: &Matrix3) -> Matrix3 {
    let mut out = [[0.0; 3]; 3];
    for (o, a_row) in out.iter_mut().zip(a) {
        for (a_k, b_row) in a_row.iter().zip(b) {
            for (v, b_kj) in o.iter_mut().zip(b_row) {
                *v += a_k * b_kj;
            }
        }
    }
    out
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The inverse of `m` by its cofactors, if its determinant isn't 0.
fn inverse(m: &Matrix3) -> Option<Matrix3> {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    Some(
        [
            [e * i - f * h, c * h - b * i, b * f - c * e],
            [f * g - d * i, a * i - c * g, c * d - a * f],
            [d * h - e * g, b * g - a * h, a * e - b * d],
        ]
        .map(|row| row.map(|x| x / det)),
    )
}

#[cfg(test)]
mod tests;
