//! Undoing prediction (RFC 9639, 9.2.5 and 9.2.6): adding each prediction to its residual, in
//! order, as each prediction needs the samples before it. These loops are where most of
//! decoding's time goes, so each predictor order has its own, with its sums unrolled.
//!
//! Every decoded sample is checked against the subframe's bit depth before it predicts the
//! next, so a hostile file can't make the values grow: with samples of at most 33 bits and
//! coefficients of at most 15, a sum of 32 products stays under 2^52, and residuals are under
//! 2^31.

use pieria_core::Error;

use crate::simd::Far;

/// What a subframe's samples are held as: `i32`, or `i64` for the 33 bits of a 32-bit stream's
/// side channel.
pub(crate) trait Sample: Copy + Default + Into<i64> {
    /// `v`, which the caller knows fits.
    fn narrow(v: i64) -> Self;

    /// `samples` as `i32`s, if that's what they are.
    fn as_i32(samples: &mut [Self]) -> Option<&mut [i32]>;

    /// [`Sample::as_i32`] for samples only read.
    fn as_i32_ref(samples: &[Self]) -> Option<&[i32]>;
}

impl Sample for i32 {
    #[inline(always)]
    fn narrow(v: i64) -> Self {
        v as i32
    }

    fn as_i32(samples: &mut [Self]) -> Option<&mut [i32]> {
        Some(samples)
    }

    fn as_i32_ref(samples: &[Self]) -> Option<&[i32]> {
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

    fn as_i32_ref(_: &[Self]) -> Option<&[i32]> {
        None
    }
}

/// The values a signed number of some bits can take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Range {
    low: i64,
    span: u64,
    bits: u32,
    /// Where errors are placed.
    at: u64,
}

impl Range {
    /// Signed numbers of `bits` bits, 1 to 33; errors say byte `at`.
    pub(crate) fn new(bits: u32, at: u64) -> Self {
        Self {
            low: -(1i64 << (bits - 1)),
            span: (1u64 << bits) - 1,
            bits,
            at,
        }
    }

    /// How many bits the range's numbers have.
    pub(crate) fn bits(self) -> u32 {
        self.bits
    }

    /// The range's lowest number and span, for numbers of at most 32 bits: `v` is in the range
    /// when `v - low`, wrapping, is at most `span` unsigned.
    pub(crate) fn narrow(self) -> (i32, u32) {
        (self.low as i32, self.span as u32)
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

/// One channel's linear predictor, for [`lpc_pair`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lpc<'a> {
    /// The coefficients, the oldest sample's first, as many as the order, 1 to 32.
    pub(crate) coefficients: &'a [i32],
    /// How far right the sums are shifted.
    pub(crate) shift: u32,
    /// The samples' bit depth.
    pub(crate) depth: u32,
    /// The range every sample must lie in.
    pub(crate) range: Range,
}

impl Lpc<'_> {
    /// Whether this predictor's sums fit 32 bits (see [`lpc`]).
    fn narrow(&self) -> bool {
        let sizes: u64 = self
            .coefficients
            .iter()
            .map(|c| u64::from(c.unsigned_abs()))
            .sum();
        sizes << (self.depth - 1) < 1 << 31
    }
}

/// [`lpc`] for two channels of a frame, `a` and `b`, as long as each other, predicted by
/// `pa` and `pb`.
///
/// Each channel's samples wait on one another, but the two channels' don't, so working out a
/// sample of each in turn keeps a processor busy while it waits on either, where it has the
/// room: with sums in 32 bits. Both are taken as
/// of the same order, the larger rounded up to a multiple of four, with zeros as the oldest
/// samples' coefficients; a channel of lower order is first predicted alone up to that order.
pub(crate) fn lpc_pair(a: &mut [i32], pa: &Lpc, b: &mut [i32], pb: &Lpc) -> Result<(), Error> {
    let order = pa
        .coefficients
        .len()
        .max(pb.coefficients.len())
        .next_multiple_of(4);
    // Sums in 64 bits are slow enough on their own that working out two chains side by side
    // gains nothing, so those channels are predicted one after the other.
    if order > 32 || order >= a.len() || a.len() != b.len() || !pa.narrow() || !pb.narrow() {
        lpc(a, pa.coefficients, pa.shift, pa.depth, pa.range)?;
        return lpc(b, pb.coefficients, pb.shift, pb.depth, pb.range);
    }
    // The padded coefficients, and each channel predicted alone up to `order`.
    let mut padded = [[0i32; 32]; 2];
    for ((p, out), to) in [pa, pb]
        .into_iter()
        .zip([&mut *a, &mut *b])
        .zip(&mut padded)
    {
        let head = out.get_mut(..order).unwrap_or_default();
        lpc(head, p.coefficients, p.shift, p.depth, p.range)?;
        let start = order - p.coefficients.len();
        for (t, &c) in to.iter_mut().skip(start).zip(p.coefficients) {
            *t = c;
        }
    }
    let [ca, cb] = padded;
    macro_rules! orders {
        ($($n:literal)*) => {
            match order {
                $($n => pair_loop::<$n>(a, pa, &ca, b, pb, &cb),)*
                _ => Ok(()),
            }
        };
    }
    orders!(4 8 12 16 20 24 28 32)
}

/// [`lpc_pair`] for order `N`, from sample `N` on: `ca` and `cb` hold the coefficients, padded.
#[inline(never)]
fn pair_loop<const N: usize>(
    a: &mut [i32],
    pa: &Lpc,
    ca: &[i32; 32],
    b: &mut [i32],
    pb: &Lpc,
    cb: &[i32; 32],
) -> Result<(), Error> {
    let (Some(&ca), Some(&cb)) = (ca.first_chunk::<N>(), cb.first_chunk::<N>()) else {
        return Ok(());
    };
    let mut first = Chain::<i32, N>::new(a, ca, pa.shift, pa.range);
    let mut second = Chain::<i32, N>::new(b, cb, pb.shift, pb.range);
    let (fa, fb) = (
        ca.get(..N.saturating_sub(4)).unwrap_or_default(),
        cb.get(..N.saturating_sub(4)).unwrap_or_default(),
    );
    for i in N..a.len().min(b.len()) {
        let ((ha, ra), (hb, rb)) = (a.split_at_mut(i), b.split_at_mut(i));
        let (Some(x), Some(y)) = (ra.first_mut(), rb.first_mut()) else {
            break;
        };
        first.step(x, far_sum(ha, fa))?;
        second.step(y, far_sum(hb, fb))?;
    }
    Ok(())
}

/// What a linear prediction is summed in: `i32` where the sums are known to fit, else `i64`.
trait Sum: Copy + Default + From<i32> + Into<i64> + std::iter::Sum {
    /// Whether this is `i32`.
    const NARROW: bool;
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
            const NARROW: bool = size_of::<$t>() == 4;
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
    let mut chain = Chain::<A, N>::new(out, c, shift, range);
    let far = c.get(..N.saturating_sub(4)).unwrap_or_default();
    // Where vector units take them, the far sums of all but the first few samples are worked
    // out on them, from a window of samples a little wider than the far ones.
    let simd = S::as_i32_ref(out).and(Far::new(far, range.bits(), A::NARROW));
    let width = far.len().next_multiple_of(8);
    let start = simd.map_or(out.len(), |_| (width + 2).clamp(N, out.len()));
    for i in N..start {
        let (head, rest) = out.split_at_mut(i);
        let Some(x) = rest.first_mut() else { break };
        chain.step(x, far_sum(head, far))?;
    }
    match (simd, S::as_i32(out)) {
        (Some(simd), Some(out)) if simd.split() => far_loop::<A, N, true>(chain, out, start, simd),
        (Some(simd), Some(out)) => far_loop::<A, N, false>(chain, out, start, simd),
        _ => Ok(()),
    }
}

/// The rest of [`lpc_loop`], from sample `start` on, with far sums from the vector units, the
/// samples split if `HALVES`.
#[inline(always)]
fn far_loop<A: Sum, const N: usize, const HALVES: bool>(
    mut chain: Chain<A, N>,
    out: &mut [i32],
    start: usize,
    simd: Far,
) -> Result<(), Error> {
    let width = N.saturating_sub(4).next_multiple_of(8);
    for i in start..out.len() {
        let (head, rest) = out.split_at_mut(i);
        let Some(x) = rest.first_mut() else { break };
        let window = head.get(i - 2 - width..i - 2).unwrap_or_default();
        chain.step(x, A::narrow(simd.sum::<HALVES>(window)))?;
    }
    Ok(())
}

/// The sum over the samples 5 to `N` places before the sample after next, for a channel whose
/// samples before the next are `head`: `far` holds those samples' coefficients.
#[inline(always)]
fn far_sum<S: Copy + Into<A>, A: Sum>(head: &[S], far: &[i32]) -> A {
    let end = head.len().saturating_sub(2);
    dot(
        head.get(end.saturating_sub(far.len())..end)
            .unwrap_or_default(),
        far,
    )
}

/// One channel's linear prediction of order `N`, summed in `A`, one sample at a time.
///
/// Each sample waits on the one before it, so the time per sample is the length of that wait:
/// one multiply-add, the shift and the residual's add. The rest of a sample's prediction is
/// summed earlier: the four newest samples' terms the step before, from samples kept at hand,
/// and the older samples' two steps before, read back from the channel long after they were
/// stored. Carrying that sum from one step to the next keeps the compiler from folding the
/// newest samples into its vector sum, which would put that sum on the wait.
struct Chain<A, const N: usize> {
    /// The coefficients of the samples 1 to 4 places back.
    near: [A; 4],
    shift: u32,
    range: Range,
    /// The three samples before the next, newest first.
    h: [A; 3],
    /// The next sample's prediction without the newest sample's term.
    partial: A,
    /// The sample after next's sum over the samples five or more places before it.
    far_next: A,
}

impl<A: Sum, const N: usize> Chain<A, N> {
    /// The chain for a channel whose first `N` samples, of `out`, are known.
    #[inline(always)]
    fn new<S: Sample + Into<A>>(out: &[S], c: [i32; N], shift: u32, range: Range) -> Self {
        let tap = |j: usize| A::from(c.get(N.wrapping_sub(j)).copied().unwrap_or(0));
        let sample = |j: usize| -> A { out.get(j).map_or(A::default(), |&s| Into::<A>::into(s)) };
        let far = c.get(..N.saturating_sub(4)).unwrap_or_default();
        Self {
            near: [tap(1), tap(2), tap(3), tap(4)],
            shift,
            range,
            h: [
                sample(N - 1),
                sample(N.wrapping_sub(2)),
                sample(N.wrapping_sub(3)),
            ],
            partial: dot(out.get(..N - 1).unwrap_or_default(), &c),
            far_next: dot(out.get(1..).unwrap_or_default(), far),
        }
    }

    /// Adds its prediction to the residual `x`, given the far sum of the sample after next
    /// (see [`far_sum`]).
    #[inline(always)]
    fn step<S: Sample>(&mut self, x: &mut S, far: A) -> Result<(), Error> {
        let [c1, c2, c3, c4] = self.near;
        let h = self.h;
        let prediction: i64 = self.partial.mul_add(c1, h[0]).shr(self.shift).into();
        let v = self.range.check(Into::<i64>::into(*x) + prediction)?;
        *x = S::narrow(v);
        self.partial = self
            .far_next
            .mul_add(c2, h[0])
            .mul_add(c3, h[1])
            .mul_add(c4, h[2]);
        self.far_next = far;
        self.h = [A::narrow(v), h[0], h[1]];
        Ok(())
    }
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
