//! The transforms and the quantiser: the inverse ones as ITU-T H.265 has them (8.6.3 and
//! 8.6.4), the forward ones made to undo them.
//!
//! A block is `n` lines of `n` values, 4 to 32. The forward transform is the transpose of the
//! inverse one's matrix, which is orthogonal but for rounding, with shifts that leave the
//! coefficients where the quantiser of 8.6.3 expects them: `2^(15 - depth - log2(n))` times an
//! orthonormal transform's.

use crate::choose::{Weigh, choose};
use crate::simd;
use crate::tables::matrix::DCT;
use crate::tables::{LEVEL_SCALE, QUANT_SCALE};

/// The matrix as 16-bit numbers: products of two of those, summed, are what processors'
/// vector instructions do best.
pub(crate) static WIDE: [[i16; 32]; 32] = wide();

#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn wide() -> [[i16; 32]; 32] {
    let mut out = [[0; 32]; 32];
    let mut k = 0;
    while k < 32 {
        let mut i = 0;
        while i < 32 {
            out[k][i] = DCT[k][i] as i16;
            i += 1;
        }
        k += 1;
    }
    out
}

/// The basis functions of the transform of `N` points, each cut to its `N` values.
#[inline(always)]
fn basis<const N: usize>() -> impl Iterator<Item = &'static [i16; N]> {
    WIDE.iter()
        .step_by(32 / N)
        .filter_map(|line| line.first_chunk::<N>())
}

/// `sums` plus `line` times `by`.
#[inline(always)]
fn add_scaled<const N: usize>(sums: &mut [i32; N], line: &[i16; N], by: i16) {
    for (s, &v) in sums.iter_mut().zip(line) {
        *s += i32::from(v) * i32::from(by);
    }
}

/// `sums` rounded by `shift` bits into `to`, within 16 bits.
#[inline(always)]
fn rounded<const N: usize>(sums: &[i32; N], shift: u32, to: &mut [i16; N]) {
    let round = 1 << (shift - 1);
    for (t, &s) in to.iter_mut().zip(sums) {
        *t = ((s + round) >> shift).clamp(-32768, 32767) as i16;
    }
}

/// The forward transform of a block of `N` lines of `N`: down its columns, then along its
/// lines, in place. `H` is half of `N`. The basis functions read the same from both ends, the
/// odd ones but for their sign, so down the columns half the products do, with the sums and the
/// differences of the block's outer lines and the ones within them. With `step` a block that
/// can't leave a level isn't transformed, which comes back as `false`, and the lines that can't
/// become zeros.
#[inline(always)]
fn forward_n<const N: usize, const H: usize>(
    depth: u32,
    step: Option<&Step>,
    block: &mut [i16],
    scratch: &mut [i16],
) -> bool {
    let shifts = forward_shifts(N, depth);
    let limits = step.map(|step| step.limits::<N>(depth));
    if let Some(limits) = limits {
        let squares = block
            .iter()
            .take(N * N)
            .map(|&v| i32::from(v) * i32::from(v));
        if u64::from(squares.sum::<i32>() as u32) <= limits.block {
            return false;
        }
    }
    let (lines, between) = (block.as_chunks_mut::<N>().0, scratch.as_chunks_mut::<N>().0);
    let mut folded = [[[0i16; N]; H]; 2];
    let [sums, differences] = &mut folded;
    let pairs = lines.iter().zip(lines.iter().take(N).rev());
    for ((s, d), (a, b)) in sums.iter_mut().zip(differences).zip(pairs) {
        for ((s, d), (&a, &b)) in s.iter_mut().zip(d).zip(a.iter().zip(b)) {
            // A residual has far fewer bits than would overflow.
            (*s, *d) = (a.wrapping_add(b), a.wrapping_sub(b));
        }
    }
    // Each line of the result is those lines, each times one number.
    let halves = folded.iter().cycle();
    for ((to, function), half) in between.iter_mut().zip(basis::<N>()).zip(halves) {
        let mut sums = [0i32; N];
        for (line, &by) in half.iter().zip(function) {
            add_scaled(&mut sums, line, by);
        }
        rounded(&sums, shifts[0], to);
    }
    for (to, from) in lines.iter_mut().zip(between.iter()) {
        let magnitudes = || {
            from.iter()
                .map(|v| u32::from(v.unsigned_abs()))
                .sum::<u32>()
        };
        if limits.is_some_and(|limits| magnitudes() <= limits.line) {
            to.fill(0);
        } else {
            along_line(shifts[1], from, to);
        }
    }
    true
}

/// One line through the forward transform: the sums of `from`'s products with each basis
/// function, rounded by `shift` bits into `to`, within 16 bits.
#[inline(always)]
pub(crate) fn along_line<const N: usize>(shift: u32, from: &[i16; N], to: &mut [i16; N]) {
    let round = 1 << (shift - 1);
    for (t, function) in to.iter_mut().zip(basis::<N>()) {
        let products = function.iter().zip(from);
        let sum: i32 = products.map(|(&m, &v)| i32::from(m) * i32::from(v)).sum();
        *t = ((sum + round) >> shift).clamp(-32768, 32767) as i16;
    }
}

/// Each of the `n` lines of `n` of `from` through the forward transform into `to`: 4 to 32,
/// rounding by `shift` bits, 1 to 16.
#[cfg(any(test, feature = "kernels"))]
pub(crate) fn along_twin(n: usize, shift: u32, from: &[i16], to: &mut [i16]) {
    fn lines<const N: usize>(shift: u32, from: &[i16], to: &mut [i16]) {
        let pairs = to
            .as_chunks_mut::<N>()
            .0
            .iter_mut()
            .zip(from.as_chunks::<N>().0);
        for (to, from) in pairs.take(N) {
            along_line(shift, from, to);
        }
    }
    match n {
        4 => lines::<4>(shift, from, to),
        8 => lines::<8>(shift, from, to),
        16 => lines::<16>(shift, from, to),
        32 => lines::<32>(shift, from, to),
        _ => {}
    }
}

/// The matrix's lines for the transform of `n` points.
#[cfg(target_arch = "x86_64")]
pub(crate) fn matrix(n: usize) -> impl Iterator<Item = &'static [i16; 32]> {
    WIDE.iter().step_by(32 / n.clamp(1, 32))
}

/// The inverse transform (8.6.4.2) of a block of `N` lines of `N`: down its columns, then
/// along its lines, in place, `H` half of `N`. Lines and columns of zeros, which most blocks
/// end in, are passed over.
#[inline(always)]
fn inverse_n<const N: usize, const H: usize>(depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    let (lines, between) = (block.as_chunks_mut::<N>().0, scratch.as_chunks_mut::<N>().0);
    // How many lines hold coefficients, and how many columns.
    let filled = |line: &&[i16; N]| line.iter().any(|&c| c != 0);
    let used = lines
        .iter()
        .take(N)
        .rposition(|l| filled(&l))
        .map_or(0, |last| last + 1);
    let width = |line: &[i16; N]| {
        line.iter()
            .rposition(|&c| c != 0)
            .map_or(0, |last| last + 1)
    };
    let across = lines.iter().take(used).map(width).max().unwrap_or(0);
    // The basis functions read the same from both ends, the odd ones but for their sign: the
    // even ones' sum plus the odd ones' is the first half, and less them the other, backwards.
    for y in 0..H {
        let mut halves = [[0i32; N]; 2];
        for (k, (line, function)) in lines.iter().zip(basis::<N>()).take(used).enumerate() {
            let by = function.get(y).copied().unwrap_or(0);
            if let Some(half) = halves.get_mut(k & 1) {
                add_scaled(half, line, by);
            }
        }
        let [even, odd] = halves;
        for (y, sign) in [(y, 1), (N - 1 - y, -1)] {
            let mut sums = even;
            for (s, o) in sums.iter_mut().zip(odd) {
                *s += sign * o;
            }
            if let Some(to) = between.get_mut(y) {
                rounded(&sums, 7, to);
            }
        }
    }
    for (to, from) in lines.iter_mut().zip(between.iter()).take(N) {
        let mut halves = [[0i32; H]; 2];
        for (k, (&by, function)) in from.iter().zip(basis::<N>()).take(across).enumerate() {
            if let (Some(half), Some(function)) = (halves.get_mut(k & 1), function.first_chunk()) {
                add_scaled::<H>(half, function, by);
            }
        }
        let [even, odd] = halves;
        let mut sums = [0i32; N];
        for (s, (e, o)) in sums.iter_mut().zip(even.iter().zip(odd)) {
            *s = e + o;
        }
        for (s, (e, o)) in sums.iter_mut().rev().zip(even.iter().zip(odd)) {
            *s = e - o;
        }
        rounded(&sums, 20 - depth, to);
    }
}

/// How many bits the sums of the forward transform of `n` points are rounded by, down the
/// columns of a residual of `depth` bits and along the lines.
#[inline(always)]
pub(crate) fn forward_shifts(n: usize, depth: u32) -> [u32; 2] {
    [n.ilog2() + depth - 9, n.ilog2() + 6]
}

/// The forward transform of the residual `block` of `depth` bits, `n` lines of `n`, in place.
#[cfg(any(test, feature = "kernels"))]
pub(crate) fn forward(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    simd::forward(simd::level(), n, depth, block, scratch);
}

/// The forward transform, or with `step` what of it may leave levels, by [`forward_n`].
#[inline(always)]
fn forward_by(
    (n, depth): (usize, u32),
    step: Option<&Step>,
    block: &mut [i16],
    scratch: &mut [i16],
) -> bool {
    match n {
        4 => forward_n::<4, 2>(depth, step, block, scratch),
        8 => forward_n::<8, 4>(depth, step, block, scratch),
        16 => forward_n::<16, 8>(depth, step, block, scratch),
        _ => forward_n::<32, 16>(depth, step, block, scratch),
    }
}

/// [`forward`] in plain Rust.
#[cfg(any(test, feature = "kernels"))]
pub(crate) fn forward_twin(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    forward_by((n, depth), None, block, scratch);
}

/// The inverse transform (8.6.4.2) of the coefficients `block` to a residual of `depth` bits,
/// in place.
pub(crate) fn inverse(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    simd::inverse(simd::level(), n, depth, block, scratch);
}

/// [`inverse`] in plain Rust.
#[inline(always)]
pub(crate) fn inverse_twin(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    match n {
        4 => inverse_n::<4, 2>(depth, block, scratch),
        8 => inverse_n::<8, 4>(depth, block, scratch),
        16 => inverse_n::<16, 8>(depth, block, scratch),
        _ => inverse_n::<32, 16>(depth, block, scratch),
    }
}

/// How coefficients of one size of block become levels: a level is the magnitude times `scale`
/// plus `add`, shifted down by `bits`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Step {
    /// Under 2^15.
    pub(crate) scale: u32,
    /// Under half of `1 << bits`.
    pub(crate) add: u32,
    /// Up to 28.
    pub(crate) bits: u32,
    /// Where coefficients stay as they are, the smallest magnitude that does, the ones below it
    /// becoming zeros; the rest is as for a level for each unit of them.
    pub(crate) kept: Option<u32>,
}

/// Up to what a residual, or what the forward transform's first pass makes of it, can leave no
/// level: the transform's sums can't come to more than its numbers allow.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// The sum of a block's squares.
    pub(crate) block: u64,
    /// The sum of the magnitudes of a line after the first pass, under 65,535.
    pub(crate) line: u32,
}

impl Step {
    /// The smallest magnitude that comes to a level.
    #[inline(always)]
    pub(crate) fn least(&self) -> u32 {
        if let Some(least) = self.kept {
            return least;
        }
        ((1 << self.bits) - self.add).div_ceil(self.scale)
    }

    /// The limits for blocks of `N` lines of `N`, of `depth` bits.
    #[inline(always)]
    pub(crate) fn limits<const N: usize>(&self, depth: u32) -> Limits {
        let [first, second] = forward_shifts(N, depth);
        // The most a sum of the second pass may be to stay under the least coefficient that
        // counts once it is rounded.
        let most = (u64::from(self.least()) << second) - (1 << (second - 1)) - 1;
        // No basis function has a number past 90, nor a length (the root of its squares' sum)
        // past `length`. A sum of products is at most the magnitudes' sum times the one, and
        // at most the product of the lengths. A line's length after the first pass is at most
        // `length` times the block's, shifted down, plus what rounding adds: half of each of
        // `N` numbers.
        let (length, rounding) = match N {
            4 => (128, 1),
            8 => (182, 2),
            16 => (257, 2),
            _ => (363, 3),
        };
        // In 256ths, so that the divisions lose little.
        let line = ((most << 8) / length).saturating_sub(rounding << 8);
        let block = (line << first) / length;
        Limits {
            block: (block * block) >> 16,
            line: (most / 90).min(65_534) as u32,
        }
    }
}

/// The levels by `step` of the residual `block` of `depth` bits, `n` lines of `n`, in place,
/// and whether there are any: if not, `block` holds nothing of use.
#[inline(always)]
pub(crate) fn levels_twin(
    (n, depth): (usize, u32),
    step: &Step,
    block: &mut [i16],
    scratch: &mut [i16],
) -> bool {
    forward_by((n, depth), Some(step), block, scratch)
        && step.twin(block.get_mut(..n * n).unwrap_or_default())
}

impl Step {
    /// Quantises coefficients in place, and says whether any level is left.
    #[inline(always)]
    pub(crate) fn twin(&self, block: &mut [i16]) -> bool {
        if let Some(least) = self.kept {
            let least = least.min(32767) as i16;
            let mut any = 0;
            for c in block {
                // Without the one number that has no opposite.
                let v = (*c).max(-32767);
                let stays = i16::from(v.abs() >= least);
                *c = v & -stays;
                any |= stays;
            }
            return any != 0;
        }
        let mut any = 0;
        for c in block {
            // Within 32 bits: a magnitude of 16 bits times a scale of 15, and under half a step.
            let level = (u32::from(c.unsigned_abs()) * self.scale + self.add) >> self.bits;
            let level = level.min(32767) as i16;
            *c = if *c < 0 { -level } else { level };
            any |= level;
        }
        any != 0
    }
}

/// How levels are scaled back to coefficients (8.6.3): times `by`, then shifted down or up.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scale {
    /// Up to 72.
    pub(crate) by: i32,
    /// Up to 7, after half of it is added to round.
    pub(crate) down: u32,
    /// 0 where `down` isn't.
    pub(crate) up: u32,
}

impl Scale {
    /// What is added before the shift down.
    #[inline(always)]
    pub(crate) fn round(&self) -> i32 {
        (1 << self.down) >> 1
    }

    /// Scales levels in place.
    #[inline(always)]
    pub(crate) fn twin(&self, block: &mut [i16]) {
        for c in block {
            let value = ((i32::from(*c) * self.by + self.round()) >> self.down) << self.up;
            *c = value.clamp(-32768, 32767) as i16;
        }
    }
}

/// A quantiser for blocks of one size: `QpY` or `QpC` plus the offset of the bit depth, and
/// how far below a half a level's remainder still rounds up.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Quantiser {
    /// `qP`, with `QpBdOffset`.
    pub(crate) qp: u32,
    /// The samples' bits.
    pub(crate) depth: u32,
    /// The part of a step from which a coefficient rounds up, in 1024ths.
    pub(crate) round: i64,
    /// Whether no level is kept, whatever the coefficients.
    pub(crate) bare: bool,
}

impl Quantiser {
    /// How it makes levels of blocks `n` across.
    #[inline(always)]
    pub(crate) fn step(&self, n: usize) -> Step {
        let scale = QUANT_SCALE.get((self.qp % 6) as usize).copied();
        let bits = 14 + self.qp / 6 + 15 - self.depth - n.ilog2();
        Step {
            scale: scale.unwrap_or(1) as u32,
            add: ((self.round << bits) >> 10) as u32,
            bits,
            kept: None,
        }
    }

    /// What leaves the coefficients of a block of `n` lines that levels are chosen for as they
    /// are, but for those under six tenths of a step, whose levels would cost more than they
    /// mend; and the scale and the shift that make them steps.
    pub(crate) fn coefficients(&self, n: usize) -> (Step, (u32, u32)) {
        let Step { scale, bits, .. } = self.step(n);
        let least = (3u64 << bits).div_ceil(5 * u64::from(scale)) as u32;
        let kept = Step {
            scale: 1,
            add: 0,
            bits: 0,
            kept: Some(least),
        };
        (kept, (scale, bits))
    }

    /// Quantises the coefficients `block` in place, and says whether any level is left.
    #[cfg(test)]
    pub(crate) fn quantise(&self, n: usize, block: &mut [i16]) -> bool {
        self.step(n)
            .twin(block.get_mut(..n * n).unwrap_or_default())
    }

    /// The levels of the residual `block`, `n` lines of `n`, in place, and whether there are
    /// any: if not, `block` holds nothing of use.
    pub(crate) fn levels(&self, n: usize, block: &mut [i16], scratch: &mut [i16]) -> bool {
        let at = simd::level();
        !self.bare && simd::levels(at, (n, self.depth), &self.step(n), block, scratch)
    }

    /// The same with levels chosen by what they cost, as `weigh` has it.
    pub(crate) fn chosen(
        &self,
        n: usize,
        block: &mut [i16],
        scratch: &mut [i16],
        weigh: Weigh<'_>,
    ) -> bool {
        let (step, scale) = self.coefficients(n);
        let any = !self.bare && simd::levels(simd::level(), (n, self.depth), &step, block, scratch);
        any && choose(weigh, n.ilog2(), scale, block)
    }

    /// Scales the levels `block` back to coefficients (8.6.3), in place.
    pub(crate) fn scale(&self, n: usize, block: &mut [i16]) {
        let by = LEVEL_SCALE.get((self.qp % 6) as usize).copied();
        // The step is `16 * by << qp / 6` and the sum is shifted down: together a shift one
        // way or the other, and either keeps within 32 bits.
        let up = 4 + (self.qp / 6) as i32 - (self.depth + n.ilog2() - 5) as i32;
        let scale = Scale {
            by: by.unwrap_or(0),
            down: (-up).max(0) as u32,
            up: up.max(0) as u32,
        };
        simd::scale(
            simd::level(),
            &scale,
            block.get_mut(..n * n).unwrap_or_default(),
        );
    }
}

#[cfg(test)]
mod tests;
