//! The two kinds of subband sample the core decodes to: `f32`, as ETSI TS 102 114 gives the
//! core in real numbers, and `i32`, the fixed-point arithmetic a lossless (XLL) stream's residual
//! was taken against, which the specification doesn't give and which was measured from ffmpeg's
//! decoder (`docs/observations/dts-fixed-core.md`).

use crate::tables::{LOSSLESS_STEP, STEP};

/// One subband sample and the arithmetic that makes it.
pub(crate) trait Sample: Copy + Default + PartialEq + std::fmt::Debug {
    /// Quantization index `q` of quantizer `abits` with scale factor `scale` (a level of D.1) and
    /// scale factor adjustment `adjust` (table 5-27).
    fn dequantize(q: i32, abits: u8, scale: u32, adjust: f32) -> Self;
    /// An XBR residual: quantization index `q` of lossless quantizer `abits` (D.2.2) with scale
    /// factor `scale` (6.3.8).
    fn residual(q: i32, abits: u8, scale: u32) -> Self;
    /// `self` plus an XBR residual.
    fn plus(self, residual: Self) -> Self;
    /// Element `e` of a high-frequency vector (D.10.2, over 2^4) with scale factor `scale`.
    fn vector(e: i8, scale: u32) -> Self;
    /// `residual` plus the ADPCM prediction from `earlier`, the newest first, by code book
    /// coefficients `c` (D.10.1, over 2^13), held to 24 bits.
    fn predict(residual: Self, c: [i16; 4], earlier: [Self; 4]) -> Self;
    /// A decimated LFE sample from its 8-bit code and scale factor (5.6, step 0.035).
    fn lfe(code: i32, scale: u32) -> Self;
    /// A joint intensity coded sample from its source's (C.3.4). The fixed-point decoder refuses
    /// joint intensity coding, whose fixed-point arithmetic wasn't measured, before it's used.
    fn scaled(source: Self, scale: f32) -> Self;
}

/// The highest and lowest predicted sample: 24 bits.
const HIGHEST: i64 = (1 << 23) - 1;
const LOWEST: i64 = -(1 << 23);

impl Sample for f32 {
    fn dequantize(q: i32, abits: u8, scale: u32, adjust: f32) -> Self {
        let step = STEP.get(usize::from(abits)).copied().unwrap_or(0) as f32 / (1 << 22) as f32;
        q as f32 * (step * scale as f32 * adjust)
    }

    fn residual(q: i32, abits: u8, scale: u32) -> Self {
        let step = LOSSLESS_STEP.get(usize::from(abits)).copied().unwrap_or(0) as f32;
        q as f32 * (step / (1 << 22) as f32 * scale as f32)
    }

    fn plus(self, residual: Self) -> Self {
        self + residual
    }

    fn vector(e: i8, scale: u32) -> Self {
        f32::from(e) / 16.0 * scale as f32
    }

    fn predict(residual: Self, c: [i16; 4], earlier: [Self; 4]) -> Self {
        let mut prediction = 0.0;
        for (&cj, &x) in c.iter().zip(&earlier) {
            prediction += f32::from(cj) / 8192.0 * x;
        }
        (residual + prediction).clamp(LOWEST as f32, HIGHEST as f32)
    }

    fn lfe(code: i32, scale: u32) -> Self {
        code as f32 * (scale as f32 * 0.035)
    }

    fn scaled(source: Self, scale: f32) -> Self {
        source * scale
    }
}

impl Sample for i32 {
    /// The step times the scale factor cut to its top 23 bits, times the index, rounded: what
    /// ffmpeg's fixed-point path gives.
    fn dequantize(q: i32, abits: u8, scale: u32, _adjust: f32) -> Self {
        Step::new(abits, scale).apply(q)
    }

    /// The step times the scale factor cut to its top 23 bits, times the index, rounded, held to
    /// 24 bits: table 6-16's arithmetic.
    fn residual(q: i32, abits: u8, scale: u32) -> Self {
        let x = Step::with(&LOSSLESS_STEP, abits, scale).apply(q);
        x.clamp(LOWEST as i32, HIGHEST as i32)
    }

    fn plus(self, residual: Self) -> Self {
        self.saturating_add(residual)
    }

    fn vector(e: i8, scale: u32) -> Self {
        ((i64::from(e) * i64::from(scale) + 8) >> 4) as i32
    }

    fn predict(residual: Self, c: [i16; 4], earlier: [Self; 4]) -> Self {
        let sum: i64 = c
            .iter()
            .zip(&earlier)
            .map(|(&cj, &x)| i64::from(cj) * i64::from(x))
            .sum();
        (i64::from(residual) + ((sum + (1 << 12)) >> 13)).clamp(LOWEST, HIGHEST) as i32
    }

    /// The scale times 0.035 kept to 1/16 (0.56 in Q23, rounded), times the code, rounded
    /// down, held to 24 bits.
    fn lfe(code: i32, scale: u32) -> Self {
        let unit = (i64::from(scale) * 4_697_620 + (1 << 22)) >> 23;
        ((i64::from(code) * unit) >> 4).clamp(LOWEST, HIGHEST) as i32
    }

    fn scaled(source: Self, scale: f32) -> Self {
        (source as f32 * scale) as i32
    }
}

/// The fixed-point core's step for one quantizer and scale factor: the step (D.2.1, over 2^22)
/// times the scale factor cut to its top 23 bits, and the bits cut, for [`Step::apply`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Step {
    top: i64,
    cut: u32,
}

impl Step {
    /// The step of quantizer `abits` with scale factor `scale`.
    pub(crate) fn new(abits: u8, scale: u32) -> Self {
        Self::with(&STEP, abits, scale)
    }

    /// The step of quantizer `abits` of step table `table` with scale factor `scale`.
    fn with(table: &[u32; 27], abits: u8, scale: u32) -> Self {
        let step = u64::from(table.get(usize::from(abits)).copied().unwrap_or(0));
        let product = step * u64::from(scale);
        let cut = (u64::BITS - product.leading_zeros()).saturating_sub(23);
        Self {
            top: (product >> cut) as i64,
            cut,
        }
    }

    /// Quantization index `q` times the step, rounded: what ffmpeg's fixed-point path gives.
    pub(crate) fn apply(self, q: i32) -> i32 {
        let x = i64::from(q) * self.top;
        if self.cut > 22 {
            return x.wrapping_shl(self.cut - 22) as i32;
        }
        let shift = 22 - self.cut;
        ((x + ((1 << shift) >> 1)) >> shift) as i32
    }
}
