//! What the picture shader does to colours ([`Colour`]), and the values it is specialized
//! with, worked out here in 64-bit floats from the specifications: BT.601's, BT.709's and
//! BT.2020's matrix coefficients and primaries, BT.2100's PQ (SMPTE ST 2084) and HLG, and the
//! EETF of Report ITU-R BT.2390-8, 5.4.1.

/// A Y'CbCr matrix: its coefficients KR and KB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
    /// BT.601 (H.273's 5 and 6): KR 0.299, KB 0.114.
    Bt601,
    /// BT.709 (H.273's 1): KR 0.2126, KB 0.0722.
    Bt709,
    /// BT.2020 and BT.2100, non-constant luminance (H.273's 9): KR 0.2627, KB 0.0593.
    Bt2020,
}

impl Matrix {
    /// The matrix of H.273's `matrix_coefficients`, where it is one of these.
    pub fn from_h273(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Bt709),
            5 | 6 => Some(Self::Bt601),
            9 => Some(Self::Bt2020),
            _ => None,
        }
    }

    /// KR and KB.
    pub fn coefficients(self) -> [f64; 2] {
        match self {
            Self::Bt601 => [0.299, 0.114],
            Self::Bt709 => [0.2126, 0.0722],
            Self::Bt2020 => [0.2627, 0.0593],
        }
    }
}

/// An HDR transfer function, BT.2100's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    /// Perceptual quantization (SMPTE ST 2084; H.273's 16), as HDR10 uses.
    Pq,
    /// Hybrid log-gamma (ARIB STD-B67; H.273's 18).
    Hlg,
}

impl Transfer {
    /// The transfer of H.273's `transfer_characteristics`, where it is one of these.
    pub fn from_h273(value: u8) -> Option<Self> {
        match value {
            16 => Some(Self::Pq),
            18 => Some(Self::Hlg),
            _ => None,
        }
    }
}

/// What a stream says of its light, in cd/m2: SMPTE ST 2086's mastering display (H.264's and
/// H.265's mastering display colour volume SEI message, AV1's `METADATA_TYPE_HDR_MDCV`) and
/// CTA-861.3's content light level (`MaxCLL`). Any may be missing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Light {
    /// The mastering display's peak luminance.
    pub mastering_peak: Option<f64>,
    /// The mastering display's black, its minimum luminance.
    pub mastering_black: Option<f64>,
    /// The brightest pixel of the content, `MaxCLL`.
    pub max_cll: Option<f64>,
}

/// The white an SDR display shows for a full signal, in cd/m2: the default target of tone
/// mapping. It is BT.2408's HDR reference white, which BT.2408 maps SDR's full signal to when
/// it converts between the two, so levels below the EETF's knee keep their brightness relative
/// to it; with 100 cd/m2 they come out twice as bright.
pub const SDR_WHITE: f64 = 203.0;

/// The mastering display's white where a stream doesn't say, in cd/m2: what HDR10 content is
/// commonly mastered on, and HLG's reference display peak.
pub const ASSUMED_PEAK: f64 = 1000.0;

/// What happens to colours.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Colour {
    /// Nothing: samples are only resampled, and requantised for the output's depth and range.
    #[default]
    Keep,
    /// R'G'B' kept, Y'CbCr derived again with another matrix (such as SDR BT.601 to BT.709);
    /// primaries and transfer are left as they are.
    Matrix {
        /// The input's matrix.
        from: Matrix,
        /// The output's matrix.
        to: Matrix,
    },
    /// HDR (BT.2100's PQ or HLG, BT.2020's primaries and matrix) to SDR (BT.709's primaries and
    /// matrix, BT.1886's gamma of 2.4): display light through BT.2390's EETF from the
    /// mastering display to an SDR display whose white is `target` cd/m2.
    ToneMap {
        /// The input's transfer.
        transfer: Transfer,
        /// What the stream says of its light; ignored for HLG, whose display is BT.2100's
        /// reference of [`ASSUMED_PEAK`].
        light: Light,
        /// The SDR display's white, from 1 to 10,000 cd/m2; [`SDR_WHITE`] usually.
        target: f64,
    },
}

/// ST 2084's constants, as BT.2100 table 4 gives them.
pub(crate) const M1: f64 = 2610.0 / 16384.0;
pub(crate) const M2: f64 = 2523.0 / 4096.0 * 128.0;
pub(crate) const C1: f64 = 3424.0 / 4096.0;
pub(crate) const C2: f64 = 2413.0 / 4096.0 * 32.0;
pub(crate) const C3: f64 = 2392.0 / 4096.0 * 32.0;

/// PQ's inverse EOTF: light, 1 being 10,000 cd/m2, as a PQ value.
pub(crate) fn pq_inverse(y: f64) -> f64 {
    let p = y.clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * p) / (1.0 + C3 * p)).powf(M2)
}

/// BT.2390's EETF from a mastering display to a target display, as PQ values: the mastering
/// display's black and white, and the target's black and white normalised to them, with the
/// knee's start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Eetf {
    pub(crate) black: f64,
    pub(crate) white: f64,
    pub(crate) min_lum: f64,
    pub(crate) max_lum: f64,
    pub(crate) knee: f64,
}

impl Eetf {
    /// The EETF from a mastering display of `black` to `white` cd/m2 to a display of
    /// `target_black` to `target_white`.
    pub(crate) fn new(black: f64, white: f64, target_black: f64, target_white: f64) -> Self {
        let [black, white, low, high] =
            [black, white, target_black, target_white].map(|l| pq_inverse(l / 10_000.0));
        let span = white - black;
        let max_lum = (high - black) / span;
        Self {
            black,
            white,
            min_lum: (low - black) / span,
            max_lum,
            knee: 1.5 * max_lum - 0.5,
        }
    }
}

impl Light {
    /// The mastering display's black and white to tone-map from to an SDR display whose white
    /// is `target` cd/m2. The white is the stream's `MaxCLL` where it gives one from the
    /// target's white to 10,000 cd/m2 (no brighter than its mastering display), else the
    /// mastering display's peak where it is from 1 to 10,000 cd/m2, else [`ASSUMED_PEAK`]. The
    /// black is the mastering display's where it is at most [`MAX_BLACK`] and below both whites,
    /// else 0. A `MaxCLL` below SDR white says the content never gets brighter than SDR, which
    /// a stream mastered for HDR doesn't mean; a black at or above the target's white would
    /// make BT.2390's maxLum negative and put every picture out black.
    pub fn range(&self, target: f64) -> [f64; 2] {
        let usable = |l: &f64| (1.0..=10_000.0).contains(l);
        let peak = self.mastering_peak.filter(usable);
        let cll = self
            .max_cll
            .filter(|c| (target..=10_000.0).contains(c))
            .map(|c| peak.map_or(c, |p| c.min(p)));
        let white = cll.or(peak).unwrap_or(ASSUMED_PEAK);
        let black = self
            .mastering_black
            .filter(|&b| (0.0..=MAX_BLACK).contains(&b) && b < white && b < target)
            .unwrap_or(0.0);
        [black, white]
    }
}

/// The darkest black a mastering display may have, in cd/m2: ST 2086's range, which H.265's
/// `min_display_mastering_luminance` (D.3.28) keeps to, up to 50,000 in units of 0.0001.
pub const MAX_BLACK: f64 = 5.0;

/// CIE 1931 xy chromaticities of red, green, blue and white.
type Primaries = [[f64; 2]; 4];

/// BT.709's primaries and D65 white (BT.709-6 table 1, item 1.3 and 1.4).
const BT709: Primaries = [
    [0.640, 0.330],
    [0.300, 0.600],
    [0.150, 0.060],
    [0.3127, 0.3290],
];
/// BT.2020's (BT.2020-2 table 3; BT.2100's are the same).
const BT2020: Primaries = [
    [0.708, 0.292],
    [0.170, 0.797],
    [0.131, 0.046],
    [0.3127, 0.3290],
];

type Matrix3 = [[f64; 3]; 3];

pub(crate) fn multiply(a: &Matrix3, b: &Matrix3) -> Matrix3 {
    let [[b00, b01, b02], [b10, b11, b12], [b20, b21, b22]] = *b;
    let columns = [[b00, b10, b20], [b01, b11, b21], [b02, b12, b22]];
    a.map(|row| columns.map(|column| row.iter().zip(column).map(|(x, y)| x * y).sum()))
}

pub(crate) fn inverse(m: &Matrix3) -> Matrix3 {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [
            (e * i - f * h) / det,
            (c * h - b * i) / det,
            (b * f - c * e) / det,
        ],
        [
            (f * g - d * i) / det,
            (a * i - c * g) / det,
            (c * d - a * f) / det,
        ],
        [
            (d * h - e * g) / det,
            (b * g - a * h) / det,
            (a * e - b * d) / det,
        ],
    ]
}

/// Linear RGB of `primaries` to CIE XYZ: each primary's XYZ for y = 1 as a column, scaled so
/// that RGB 1, 1, 1 is the white.
fn to_xyz(primaries: &Primaries) -> Matrix3 {
    let xyz = |[x, y]: [f64; 2]| [x / y, 1.0, (1.0 - x - y) / y];
    let [[rx, ry, rz], [gx, gy, gz], [bx, by, bz], w] = primaries.map(xyz);
    let columns = [[rx, gx, bx], [ry, gy, by], [rz, gz, bz]];
    let inv = inverse(&columns);
    let [sr, sg, sb] = inv.map(|row| row.iter().zip(w).map(|(m, v)| m * v).sum::<f64>());
    columns.map(|[r, g, b]| [r * sr, g * sg, b * sb])
}

/// Linear BT.2020 RGB to linear BT.709 RGB.
pub(crate) fn bt2020_to_bt709() -> Matrix3 {
    multiply(&inverse(&to_xyz(&BT709)), &to_xyz(&BT2020))
}

/// Linear BT.709 RGB to linear BT.2020 RGB.
pub(crate) fn bt709_to_bt2020() -> Matrix3 {
    multiply(&inverse(&to_xyz(&BT2020)), &to_xyz(&BT709))
}

/// The shader's colour constants, `constant_id` 3 to 24, as 32-bit values.
pub(crate) fn constants(colour: &Colour) -> Vec<u32> {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let (mode, from, to, gamut, eetf, target) = match *colour {
        Colour::Keep => (0, Matrix::Bt709, Matrix::Bt709, identity, None, SDR_WHITE),
        Colour::Matrix { from, to } => (1, from, to, identity, None, SDR_WHITE),
        Colour::ToneMap {
            transfer,
            light,
            target,
        } => {
            let [black, white] = match transfer {
                Transfer::Pq => light.range(target),
                Transfer::Hlg => [0.0, ASSUMED_PEAK],
            };
            let mode = if transfer == Transfer::Pq { 2 } else { 3 };
            let eetf = Eetf::new(black, white, 0.0, target);
            let gamut = bt2020_to_bt709();
            (
                mode,
                Matrix::Bt2020,
                Matrix::Bt709,
                gamut,
                Some(eetf),
                target,
            )
        }
    };
    let eetf = eetf.unwrap_or(Eetf {
        black: 0.0,
        white: 1.0,
        min_lum: 0.0,
        max_lum: 1.0,
        knee: 1.0,
    });
    let [in_kr, in_kb] = from.coefficients();
    let [out_kr, out_kb] = to.coefficients();
    let floats = [in_kr, in_kb, out_kr, out_kb]
        .into_iter()
        .chain(gamut.into_iter().flatten())
        .chain([
            eetf.black,
            eetf.white,
            eetf.min_lum,
            eetf.max_lum,
            eetf.knee,
        ])
        .chain([target, ASSUMED_PEAK, hlg_gamma(ASSUMED_PEAK)]);
    std::iter::once(mode)
        .chain(floats.map(|f| (f as f32).to_bits()))
        .collect()
}

/// HLG's system gamma for a display of nominal peak `peak` cd/m2 (BT.2100 note 5f).
pub(crate) fn hlg_gamma(peak: f64) -> f64 {
    1.2 + 0.42 * (peak / 1000.0).log10()
}

#[cfg(test)]
mod tests;
