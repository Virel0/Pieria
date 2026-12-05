//! Undoing prediction (RFC 9639, 9.2.5 and 9.2.6): adding each prediction to its residual, in
//! order, as each prediction needs the samples before it. These loops are where most of
//! decoding's time goes, so each predictor order has its own, with its sums unrolled.
//!
//! Every decoded sample is checked against the subframe's bit depth before it predicts the
//! next, so a hostile file can't make the values grow: with samples of at most 33 bits and
//! coefficients of at most 15, a sum of 32 products stays under 2^52, and residuals are under
//! 2^31.

use pieria_core::Error;

/// What a subframe's samples are held as: `i32`, or `i64` for the 33 bits of a 32-bit stream's
/// side channel.
pub(crate) trait Sample: Copy + Default + Into<i64> {
    /// `v`, which the caller knows fits.
    fn narrow(v: i64) -> Self;

    /// `samples` as `i32`s, if that's what they are.
    fn as_i32(samples: &mut [Self]) -> Option<&mut [i32]>;
}

impl Sample for i32 {
    #[inline(always)]
    fn narrow(v: i64) -> Self {
        v as i32
    }

    fn as_i32(samples: &mut [Self]) -> Option<&mut [i32]> {
        Some(samples)
    }
}

impl Sample for i64 {
    #[inline(always)]
    fn narrow(v: i64) -> Self {
        v
    }

    fn as_i32(_: &mut [Self]) -> Option<&mut [i32]> {
        None
    }
}

/// The values a signed number of some bits can take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Range {
    low: i64,
    span: u64,
    /// Where errors are placed.
    at: u64,
}

impl Range {
    /// Signed numbers of `bits` bits, 1 to 33; errors say byte `at`.
    pub(crate) fn new(bits: u32, at: u64) -> Self {
        Self {
            low: -(1i64 << (bits - 1)),
            span: (1u64 << bits) - 1,
            at,
        }
    }

    /// Whether `v` is in the range.
    #[inline(always)]
    pub(crate) fn contains(self, v: i64) -> bool {
        (v.wrapping_sub(self.low) as u64) <= self.span
    }

    /// Where errors are placed.
    pub(crate) fn at(self) -> u64 {
        self.at
    }

    /// `v`, if it's in the range.
    #[inline(always)]
    fn check(self, v: i64) -> Result<i64, Error> {
        if !self.contains(v) {
            return Err(Error::Invalid {
                at: self.at,
                what: "a predicted sample outside its subframe's bit depth",
            });
        }
        Ok(v)
    }
}

/// Adds a fixed predictor's predictions of `order` 0 to 4 to the residuals in `out` after its
/// warm-up samples.
pub(crate) fn fixed<S: Sample>(out: &mut [S], order: usize, range: Range) -> Result<(), Error> {
    let (warm, rest) = out.split_at_mut(order.min(out.len()));
    // The last four samples, newest first, as the predictors use them.
    let mut h = [0i64; 4];
    for (slot, &x) in h.iter_mut().zip(warm.iter().rev()) {
        *slot = x.into();
    }
    match order {
        0 => fixed_loop(rest, h, range, |_| 0),
        1 => fixed_loop(rest, h, range, |h| h[0]),
        2 => fixed_loop(rest, h, range, |h| 2 * h[0] - h[1]),
        3 => fixed_loop(rest, h, range, |h| 3 * h[0] - 3 * h[1] + h[2]),
        _ => fixed_loop(rest, h, range, |h| 4 * h[0] - 6 * h[1] + 4 * h[2] - h[3]),
    }
}

/// One fixed predictor's loop, given the four samples before `rest`, newest first.
#[inline(always)]
fn fixed_loop<S: Sample>(
    rest: &mut [S],
    mut h: [i64; 4],
    range: Range,
    prediction: impl Fn([i64; 4]) -> i64,
) -> Result<(), Error> {
    for x in rest.iter_mut() {
        let v = range.check((*x).into() + prediction(h))?;
        *x = S::narrow(v);
        h = [v, h[0], h[1], h[2]];
    }
    Ok(())
}

/// Adds a linear predictor's predictions to the residuals in `out` after its warm-up samples:
/// `coefficients` (oldest sample's first, as many as the order, 1 to 32) times the samples
/// before, summed and shifted right by `shift`. The samples are of `depth` bits.
pub(crate) fn lpc<S: Sample>(
    out: &mut [S],
    coefficients: &[i32],
    shift: u32,
    depth: u32,
    range: Range,
) -> Result<(), Error> {
    // A sum of products can't be larger than the coefficients' sizes added up, times the
    // largest sample. When that fits 32 bits, as it does for most 16-bit audio, the sums are
    // done in 32 bits, four products to an instruction on vector units; else in 64.
    let sizes: u64 = coefficients
        .iter()
        .map(|c| u64::from(c.unsigned_abs()))
        .sum();
    let narrow = sizes << (depth - 1) < 1 << 31;
    macro_rules! orders {
        ($($n:literal)*) => {
            match (S::as_i32(out), coefficients.len()) {
                $((Some(out), $n) if narrow => {
                    lpc_loop::<i32, i32, $n>(out, coefficients, shift, range)
                })*
                $((_, $n) => lpc_loop::<S, i64, $n>(out, coefficients, shift, range),)*
                _ => Ok(()),
            }
        };
    }
    orders!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32)
}

/// What a linear prediction is summed in: `i32` where the sums are known to fit, else `i64`.
trait Sum: Copy + Default + From<i32> + Into<i64> + std::iter::Sum {
    /// `v`, which the caller knows fits.
    fn narrow(v: i64) -> Self;
    /// `self + a * b`.
    fn mul_add(self, a: Self, b: Self) -> Self;
    /// `self >> shift`.
    fn shr(self, shift: u32) -> Self;
}

macro_rules! sum {
    ($t:ty) => {
        impl Sum for $t {
            #[inline(always)]
            fn narrow(v: i64) -> Self {
                v as $t
            }
            #[inline(always)]
            fn mul_add(self, a: Self, b: Self) -> Self {
                self + a * b
            }
            #[inline(always)]
            fn shr(self, shift: u32) -> Self {
                self >> shift
            }
        }
    };
}
sum!(i32);
sum!(i64);

/// [`lpc`] for order `N`, summing in `A`.
///
/// Each sample waits on the one before it, so the time per sample is the length of that wait:
/// one multiply-add, the shift and the residual's add. The rest of a sample's prediction is
/// summed earlier: the four newest samples' terms the iteration before, from samples kept at
/// hand, and the older samples' two iterations before, read back from `out` long after they
/// were stored. Carrying that sum from one iteration to the next keeps the compiler from
/// folding the newest samples into its vector sum, which would put that sum on the wait.
#[inline(never)]
fn lpc_loop<S: Sample + Into<A>, A: Sum, const N: usize>(
    out: &mut [S],
    coefficients: &[i32],
    shift: u32,
    range: Range,
) -> Result<(), Error> {
    let Ok(c) = <[i32; N]>::try_from(coefficients) else {
        return Ok(());
    };
    // The coefficient of the sample `j` places back, 1 to 4, and those further back.
    let tap = |j: usize| A::from(c.get(N.wrapping_sub(j)).copied().unwrap_or(0));
    let (c1, c2, c3, c4) = (tap(1), tap(2), tap(3), tap(4));
    let far = c.get(..N.saturating_sub(4)).unwrap_or_default();
    let sample = |j: usize| -> A { out.get(j).map_or(A::default(), |&s| Into::<A>::into(s)) };
    // For sample N: the three samples before it, newest first; its prediction without the
    // newest's term; and the next sample's sum over the samples five or more back.
    let mut h = [
        sample(N - 1),
        sample(N.wrapping_sub(2)),
        sample(N.wrapping_sub(3)),
    ];
    let mut partial: A = dot(out.get(..N - 1).unwrap_or_default(), &c);
    let mut far_next: A = dot(out.get(1..).unwrap_or_default(), far);
    for i in N..out.len() {
        let Some((x, before)) = out.get_mut(i + 1 - N..=i).and_then(|w| w.split_last_mut()) else {
            break;
        };
        let prediction: i64 = partial.mul_add(c1, h[0]).shr(shift).into();
        let v = range.check(Into::<i64>::into(*x) + prediction)?;
        *x = S::narrow(v);
        partial = far_next
            .mul_add(c2, h[0])
            .mul_add(c3, h[1])
            .mul_add(c4, h[2]);
        far_next = dot(before.get(1..).unwrap_or_default(), far);
        h = [A::narrow(v), h[0], h[1]];
    }
    Ok(())
}

/// The sum of `samples` times `coefficients`, pair by pair, as far as the shorter goes.
#[inline(always)]
fn dot<S: Copy + Into<A>, A: Sum>(samples: &[S], coefficients: &[i32]) -> A {
    samples
        .iter()
        .zip(coefficients)
        .map(|(&s, &c)| A::default().mul_add(s.into(), A::from(c)))
        .sum()
}

#[cfg(test)]
mod tests;
