//! Sums of absolute differences over rows of samples as the planes hold them, 16 bits each:
//! what the fast motion search measures straight from the source and the reference, a row
//! of a block at a time. Any 16-bit values give the twins' sums: the differences are taken
//! in 16 bits without a sign and added in 32-bit lanes. A sum is given modulo 2^32, which
//! the lanes' sums added together are too, however long the row; it is the sum itself for
//! rows of up to 65,537 samples, and a block's are 64 at most. A row on its own has SSE4.1
//! code (its SSE2 part) only: on aarch64 the compiler's own NEON code for the twins was
//! faster than hand-written NEON a row at a time. A block of 8, 16, 32 or 64 samples a side
//! has code of its own for each size on both, which reads its rows without a check for
//! each and keeps the sums in a register between looks at the bound; on x86-64 a block
//! whose samples are all under 256 is summed from bytes ([`sad_block_narrow`]).

use super::Level;

/// The sum of absolute differences of `a` and `b`, as long as the shorter, modulo 2^32,
/// with the instructions of `at`, which the processor must have.
#[inline]
pub(crate) fn sad(at: Level, a: &[u16], b: &[u16]) -> u32 {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 => super::x86::sad_rows_sse41(a, b),
        _ => sad_twin(a, b),
    }
}

/// [`sad`] in plain Rust: its twin.
#[inline]
pub(crate) fn sad_twin(a: &[u16], b: &[u16]) -> u32 {
    let mut sum = 0u32;
    for (&x, &y) in a.iter().zip(b) {
        sum = sum.wrapping_add(u32::from(x.abs_diff(y)));
    }
    sum
}

/// The sum of absolute differences of `s` and the mean of `a` and `b` rounded up, sample
/// by sample, as long as the shortest, modulo 2^32: a block's row against a guess at the
/// reference half a sample away. With the instructions of `at`, which the processor must
/// have.
#[inline]
pub(crate) fn sad_mean(at: Level, s: &[u16], a: &[u16], b: &[u16]) -> u32 {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 => super::x86::sad_mean_sse41(s, a, b),
        _ => sad_mean_twin(s, a, b),
    }
}

/// [`sad_mean`] in plain Rust: its twin.
#[inline]
pub(crate) fn sad_mean_twin(s: &[u16], a: &[u16], b: &[u16]) -> u32 {
    let mut sum = 0u32;
    for ((&s, &a), &b) in s.iter().zip(a).zip(b) {
        let mean = (u32::from(a) + u32::from(b)).div_ceil(2);
        sum = sum.wrapping_add(u32::from(s).abs_diff(mean));
    }
    sum
}

/// The sum of squared differences of `a` and `b`, as long as the shorter, whose samples are
/// at most 12 bits. The differences are taken in 16 bits, so that the compiler multiplies
/// 16 bits by 16 and adds in 32-bit lanes on both architectures; a lane's sum over 256
/// samples stays under 2^32.
pub(crate) fn sse(a: &[u16], b: &[u16]) -> u64 {
    let parts = a.chunks(256).zip(b.chunks(256));
    parts
        .map(|(a, b)| {
            let mut sum = 0i32;
            for (&x, &y) in a.iter().zip(b) {
                let d = i32::from((x as i16).wrapping_sub(y as i16));
                sum = sum.wrapping_add(d * d);
            }
            u64::from(sum as u32)
        })
        .sum()
}

/// A square block of a plane and the block of another it is measured against: each the
/// samples from the block's first to its plane's last, a row every `stride`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pair<'a> {
    /// The block measured, and how far apart its rows start.
    pub(crate) block: (&'a [u16], usize),
    /// The block it is measured against, likewise.
    pub(crate) against: (&'a [u16], usize),
    /// How far after each sample of `against` the sample it is averaged with lies, to
    /// measure against the means ([`sad_mean`]); none to measure against `against` itself.
    pub(crate) mean_with: Option<usize>,
    /// The blocks' side.
    pub(crate) n: usize,
}

/// How many rows are summed between two looks at whether the sum has reached its bound.
pub(crate) const LOOK: usize = 4;

/// The sum of [`sad`], or of [`sad_mean`], over the `n` rows of `pair`, until it reaches
/// `stop`: looked at every [`LOOK`] rows, the sum so far is given once it is `stop` or
/// more, as a search that only asks whether a block beats its best does not need the rest.
/// A row either plane doesn't hold whole ends the sum. With the instructions of `at`, which
/// the processor must have.
#[inline]
pub(crate) fn sad_block(at: Level, pair: &Pair<'_>, stop: u64) -> u64 {
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        super::Kind::Neon => super::aarch64::sad_block(pair, stop),
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 => super::x86::sad_block_sse41(pair, stop),
        _ => sad_block_twin(pair, stop),
    }
}

/// [`sad_block`] for blocks whose samples are all under 256, as those of a picture of 8 bits
/// and of its reconstruction are: the same sum, which SSE4.1 (its SSE2 part) makes from
/// bytes, sixteen samples a step. With a sample of 256 or more the sum may be another.
#[inline]
pub(crate) fn sad_block_narrow(at: Level, pair: &Pair<'_>, stop: u64) -> u64 {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 => super::x86::sad_block_narrow_sse41(pair, stop),
        #[cfg(target_arch = "aarch64")]
        super::Kind::Neon => super::aarch64::sad_block_narrow(pair, stop),
        _ => sad_block(at, pair, stop),
    }
}

/// A row of a block, the row it is measured against, and the row that one is averaged
/// with, if any.
pub(super) type Rows<'a> = (&'a [u16], &'a [u16], Option<&'a [u16]>);

/// Row `i` of the blocks of `pair`; none if a plane doesn't hold one of them whole.
#[inline]
pub(super) fn rows<'a>(pair: &Pair<'a>, i: usize) -> Option<Rows<'a>> {
    let row = |(samples, stride): (&'a [u16], usize), after: usize| {
        let from = i * stride + after;
        samples.get(from..from + pair.n)
    };
    let with = match pair.mean_with {
        Some(after) => Some(row(pair.against, after)?),
        None => None,
    };
    Some((row(pair.block, 0)?, row(pair.against, 0)?, with))
}

/// [`sad_block`] in plain Rust: its twin.
#[inline]
pub(crate) fn sad_block_twin(pair: &Pair<'_>, stop: u64) -> u64 {
    let mut total = 0u64;
    for i in 0..pair.n {
        let Some((s, a, with)) = rows(pair, i) else {
            break;
        };
        total += u64::from(match with {
            Some(b) => sad_mean_twin(s, a, b),
            None => sad_twin(s, a),
        });
        if i % LOOK == LOOK - 1 && total >= stop {
            break;
        }
    }
    total
}

#[cfg(test)]
mod tests;
