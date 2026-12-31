//! Sums of absolute differences of blocks of bytes: what the fast motion search measures of
//! a picture of 8 bits, from copies of the source and of the reference that hold a sample
//! in a byte, sixteen to a register where the planes' 16 bits hold eight. NEON adds the
//! differences of sixteen bytes into eight 16-bit lanes; SSE4.1 (its SSE2 part) sums them
//! with `PSADBW`, and AVX2, where the processor has it, thirty-two at a time.

use super::Level;
use super::rows::LOOK;

/// A square block of bytes and the block it is measured against: each the bytes from the
/// block's first on, a row every `stride`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pair<'a> {
    /// The block measured, and how far apart its rows start.
    pub(crate) block: (&'a [u8], usize),
    /// The block it is measured against, likewise.
    pub(crate) against: (&'a [u8], usize),
    /// How far after each byte of `against` the byte it is averaged with lies, rounding
    /// up, to measure against the means; none to measure against `against` itself.
    pub(crate) mean_with: Option<usize>,
    /// The blocks' side.
    pub(crate) n: usize,
}

/// The sum of absolute differences over the `n` rows of `pair`, until it reaches `stop`:
/// looked at every [`LOOK`] rows, the sum so far is given once it is `stop` or more. A row
/// either side doesn't hold whole ends the sum. With the instructions of `at`, which the
/// processor must have.
#[inline]
pub(crate) fn sad(at: Level, pair: &Pair<'_>, stop: u64) -> u64 {
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        super::Kind::Neon => super::aarch64::sad_bytes(pair, stop),
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 => super::x86::sad_bytes(pair, stop, true),
        _ => sad_twin(pair, stop),
    }
}

/// [`sad`] with SSE4.1 alone, whatever else the processor has: for the tests and the fuzz
/// target, which compare it with the twin too.
#[cfg(all(target_arch = "x86_64", any(test, feature = "twins")))]
pub(crate) fn sad_narrow(at: Level, pair: &Pair<'_>, stop: u64) -> u64 {
    match at.0 {
        super::Kind::Sse41 => super::x86::sad_bytes(pair, stop, false),
        _ => sad_twin(pair, stop),
    }
}

/// Rows of `N` bytes, a row every `stride`, all of which a slice holds: checked once, when
/// it is made, so that a kernel reads a block's rows without a check for each. The only
/// code here that reads through a pointer.
#[derive(Debug, Clone, Copy)]
pub(super) struct Held<'a, const N: usize> {
    samples: &'a [u8],
    stride: usize,
    /// The last row's number.
    last: usize,
}

impl<'a, const N: usize> Held<'a, N> {
    /// The first `count` rows of `samples`; none unless it holds them whole, or for no
    /// rows.
    #[inline]
    pub(super) fn new(samples: &'a [u8], stride: usize, count: usize) -> Option<Self> {
        let last = count.checked_sub(1)?;
        let end = last.checked_mul(stride)?.checked_add(N)?;
        (end <= samples.len()).then_some(Self {
            samples,
            stride,
            last,
        })
    }

    /// Row `i`, or the last row for an `i` past it.
    #[inline(always)]
    pub(super) fn row(&self, i: usize) -> &'a [u8; N] {
        let at = i.min(self.last) * self.stride;
        // SAFETY: `at` is at most `last * stride`, and `new` checked that the slice holds
        // `N` bytes from there; the fields are set nowhere else. A `[u8; N]` has no
        // alignment to keep, and the reference lives no longer than the slice's borrow.
        unsafe { &*self.samples.as_ptr().add(at).cast::<[u8; N]>() }
    }
}

/// A row of a block, the row it is measured against, and the row that one is averaged
/// with, if any.
type Rows<'a> = (&'a [u8], &'a [u8], Option<&'a [u8]>);

/// Row `i` of the blocks of `pair`; none if a side doesn't hold one of them whole.
#[inline]
fn rows<'a>(pair: &Pair<'a>, i: usize) -> Option<Rows<'a>> {
    let row = |(samples, stride): (&'a [u8], usize), after: usize| {
        let from = i * stride + after;
        samples.get(from..from + pair.n)
    };
    let with = match pair.mean_with {
        Some(after) => Some(row(pair.against, after)?),
        None => None,
    };
    Some((row(pair.block, 0)?, row(pair.against, 0)?, with))
}

/// [`sad`] in plain Rust: its twin.
#[inline]
pub(crate) fn sad_twin(pair: &Pair<'_>, stop: u64) -> u64 {
    let mut total = 0u64;
    for i in 0..pair.n {
        let Some((s, a, with)) = rows(pair, i) else {
            break;
        };
        let line: u32 = match with {
            Some(b) => (s.iter().zip(a).zip(b))
                .map(|((&s, &a), &b)| {
                    let mean = (u32::from(a) + u32::from(b)).div_ceil(2);
                    u32::from(s).abs_diff(mean)
                })
                .sum(),
            None => (s.iter().zip(a))
                .map(|(&s, &a)| u32::from(s.abs_diff(a)))
                .sum(),
        };
        total += u64::from(line);
        if i % LOOK == LOOK - 1 && total >= stop {
            break;
        }
    }
    total
}

#[cfg(test)]
mod tests;
