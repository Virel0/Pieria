//! What a choice costs: its distortion and λ times its bits, after Sullivan and Wiegand,
//! "Rate-distortion optimization for video compression" (IEEE Signal Processing Magazine,
//! 1998), with the sums of absolute (transformed) differences as distortion and Wiegand et al.'s
//! λ for them, `sqrt(0.85 · 2^((QP − 12) / 3))` ("Rate-constrained coder control and comparison
//! of video coding standards", IEEE Transactions on Circuits and Systems for Video Technology,
//! 2003). In whole numbers, so that every machine makes the same choices.

use crate::mb::Vector;

/// `16 · sqrt(0.85 · 2^((QP − 12) / 3))` for QP 0 to 5, each step of six doubling it, in 256ths.
const LAMBDA: [u32; 6] = [944, 1_060, 1_190, 1_335, 1_499, 1_682];

/// The most steps past the coarsest quantiser's that [`Lambda::new`] takes: there λ has blocks go
/// without what mends little for its bits.
pub(crate) const THRIFT: u8 = 24;

/// λ at one QP, in sixteenths.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lambda(u32);

impl Lambda {
    pub(crate) fn new(qp: u8) -> Self {
        let base = LAMBDA.get(usize::from(qp % 6)).copied().unwrap_or(0);
        Self(((base << (qp / 6)) + 128) >> 8)
    }

    /// What `bits` bits cost, on the scale of a sum of absolute differences.
    #[inline(always)]
    pub(crate) fn of(self, bits: u32) -> u32 {
        (self.0 * bits + 8) >> 4
    }

    /// What `bits` bits cost on the scale of a sum of squared differences: with λ squared, as
    /// Sullivan and Wiegand have it.
    #[inline(always)]
    pub(crate) fn of_squares(self, bits: u32) -> u32 {
        (self.0 * self.0 / 16).saturating_mul(bits) >> 4
    }

    /// What coding vector `mv` with prediction `from` costs.
    #[inline(always)]
    pub(crate) fn vector(self, mv: Vector, from: Vector) -> u32 {
        let [a, b] = mv;
        let [c, d] = from;
        self.of(difference_bits(a, c) + difference_bits(b, d))
    }
}

/// About how many bits the difference of two components takes: the length of its signed
/// Exp-Golomb code, which CABAC's binarization comes near.
#[inline(always)]
fn difference_bits(a: i16, b: i16) -> u32 {
    let d = (i32::from(a) - i32::from(b)).unsigned_abs();
    2 * (32 - d.leading_zeros()) + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lambda_is_the_published_one() {
        for qp in 0..=51u8 {
            let exact = 16.0 * (0.85 * 2f64.powf((f64::from(qp) - 12.0) / 3.0)).sqrt();
            let error = (f64::from(Lambda::new(qp).0) - exact).abs();
            assert!(error <= 0.51 + exact * 0.002, "QP {qp}: {exact}");
        }
    }

    #[test]
    fn longer_differences_cost_more() {
        let l = Lambda::new(28);
        assert_eq!(l.vector([5, 5], [5, 5]), l.of(2));
        assert!(l.vector([6, 5], [5, 5]) < l.vector([-20, 5], [5, 5]));
    }
}
