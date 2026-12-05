//! The vector and carry-less multiply instructions some loops use where a benchmark showed a
//! gain (`docs/decisions/simd.md`), each beside the scalar code that does the same work, its
//! twin: the twin is what every processor without the instructions runs, and what tests and
//! the `flac_simd` fuzz target compare these with, bit for bit.
//!
//! The only `unsafe` here is calling a function compiled for some instructions, right after
//! checking at run time that the processor has them, and NEON's loads, each from an array of
//! the length it reads. The functions themselves take slices and integers, never pointers.
//!
//! - **CRC-16 of a frame** (RFC 9639, 9.3): the frame is folded 64 bytes at a time into four
//!   128-bit remainders by carry-less multiplication, PCLMULQDQ on x86-64 and PMULL on
//!   aarch64, then the table code finishes the last bytes. The twin is [`crate::crc::crc16`]'s
//!   table code.
//! - **Linear prediction's far sums** (RFC 9639, 9.2.6): each sample's terms from five or more
//!   samples back, which `crate::predict` works out ahead of the sample (see its `Chain`). On
//!   x86-64, SSE2 multiplies 32-bit numbers slowly, but 16-bit ones eight at a time with
//!   PMADDWD, so the samples are cut to 16 bits, or split into their low 12 bits and the rest
//!   where they're wider, and the sums added up in 32 bits. On aarch64, NEON multiplies 32-bit
//!   numbers well and the compiler uses it, except for sums that need 64 bits, which are split
//!   the same way. Both are done only where every sum is known to fit 32 bits (see
//!   [`Far::new`]), so they are exact. The twin is `crate::predict`'s `dot`.

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "x86_64")]
mod x86;

/// CRC-16's polynomial, x^16 + x^15 + x^2 + 1, with its x^16 term.
const POLY: u32 = 0x1_8005;

/// x^n mod the polynomial, as the 16 coefficients of x^15 down to x^0.
const fn power(n: u32) -> u64 {
    let mut r: u32 = 1;
    let mut i = 0;
    while i < n {
        r <<= 1;
        if r & 0x1_0000 != 0 {
            r ^= POLY;
        }
        i += 1;
    }
    r as u64
}

/// Moving a 128-bit remainder past four blocks of 16 bytes multiplies its high and low
/// halves by x^576 and x^512, whose remainders these are.
const FOUR: (u64, u64) = (power(576), power(512));

/// [`FOUR`] for one block: x^192 and x^128.
const ONE: (u64, u64) = (power(192), power(128));

/// The shortest data folded rather than run through the tables: four blocks to start from.
pub(crate) const FOLD_FROM: usize = 64;

/// `data` reduced to 16 bytes and a tail that give the same CRC-16 when run through the table
/// code one after the other, if this processor has a carry-less multiply and `data` is at
/// least [`FOLD_FROM`] bytes long.
pub(crate) fn fold_crc16(data: &[u8]) -> Option<([u8; 16], &[u8])> {
    if data.len() < FOLD_FROM {
        return None;
    }
    #[cfg(target_arch = "x86_64")]
    return x86::fold_crc16(data);
    #[cfg(target_arch = "aarch64")]
    return aarch64::fold_crc16(data);
    #[allow(unreachable_code)]
    None
}

/// The folding itself, given a carry-less multiply of two 64-bit polynomials; inlined into
/// each architecture's function, compiled for its instruction.
///
/// The data, as a polynomial with its first bit the highest coefficient, has the same CRC as
/// any polynomial that leaves the same remainder divided by CRC-16's. So each block of 16 bytes
/// folds into the remainder of those before: the remainder times x^128, plus the block, where
/// the remainder's high half times x^192 and its low half times x^128 are each replaced by
/// their remainders' products, below x^80. Four remainders run side by side, one per block of
/// every 64 bytes, as each product takes several cycles; they are folded into one at the end.
#[inline(always)]
fn fold(data: &[u8], clmul: impl Fn(u64, u64) -> u128) -> ([u8; 16], &[u8]) {
    let block = |b: &[u8; 16]| u128::from_be_bytes(*b);
    let step =
        |r: u128, (high, low): (u64, u64)| clmul((r >> 64) as u64, high) ^ clmul(r as u64, low);
    let (blocks, tail) = data.as_chunks::<16>();
    let (fours, rest) = blocks.as_chunks::<4>();
    let mut r = [0u128; 4];
    if let Some((first, more)) = fours.split_first() {
        r = first.map(|b| block(&b));
        for four in more {
            for (r, b) in r.iter_mut().zip(four) {
                *r = step(*r, FOUR) ^ block(b);
            }
        }
    }
    let [a, b, c, d] = r;
    let mut r = step(step(step(a, ONE) ^ b, ONE) ^ c, ONE) ^ d;
    for b in rest {
        r = step(r, ONE) ^ block(b);
    }
    (r.to_be_bytes(), tail)
}

/// Whether this processor has the vector units [`Far::sum`] uses.
fn has_vectors() -> bool {
    #[cfg(target_arch = "x86_64")]
    return x86::has_sse2();
    #[cfg(target_arch = "aarch64")]
    return aarch64::has_neon();
    #[allow(unreachable_code)]
    false
}

/// Where samples are split for far sums: their low bits, as many as this, and the rest.
const SPLIT: u32 = 12;

/// Far sums' coefficients set out for the vector units, the oldest sample's first, with zeros
/// in front up to a multiple of eight.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Far {
    lanes: [i16; 32],
    /// Whether samples are split (see [`SPLIT`]); else they fit 16 bits.
    split: bool,
}

impl Far {
    /// The far sums of `coefficients` (at most 28, each of 15 bits at most), over samples of
    /// `depth` bits, if the vector units can work them out exactly; `narrow` if the caller
    /// sums in 32 bits.
    ///
    /// A sum of products is at most the coefficients' sizes added up times the largest factor,
    /// so they fit 32 bits when that does: with samples of at most 16 bits, or else with each
    /// sample's low 12 bits, and with the rest, which must fit 16 bits.
    pub(crate) fn new(coefficients: &[i32], depth: u32, narrow: bool) -> Option<Self> {
        let sizes: u64 = coefficients
            .iter()
            .map(|c| u64::from(c.unsigned_abs()))
            .sum();
        let fits = |largest: u64| sizes.saturating_mul(largest) < 1 << 31;
        let whole = depth <= 16 && fits(1 << 15);
        let split =
            depth <= 16 + SPLIT && fits(1 << SPLIT) && fits(1 << depth.saturating_sub(1 + SPLIT));
        let width = coefficients.len().next_multiple_of(8);
        if coefficients.is_empty()
            || width > 32
            || coefficients.iter().any(|&c| i16::try_from(c).is_err())
        {
            return None;
        }
        // On x86-64 both ways gain; on aarch64, only splitting sums the caller would do in 64
        // bits.
        let split = match (cfg!(target_arch = "x86_64"), whole, split) {
            (true, true, _) => false,
            (true, false, true) => true,
            (false, _, true) if !narrow => true,
            _ => return None,
        };
        if !has_vectors() {
            return None;
        }
        let mut lanes = [0i16; 32];
        for (lane, &c) in lanes
            .iter_mut()
            .skip(width - coefficients.len())
            .zip(coefficients)
        {
            *lane = c as i16;
        }
        Some(Self { lanes, split })
    }

    /// Whether samples are split (see [`SPLIT`]); [`Far::sum`] must be told.
    pub(crate) fn split(&self) -> bool {
        self.split
    }

    /// The sum of the coefficients times `samples`, as many as the coefficients rounded up to
    /// a multiple of eight (the first few times the zeros in front), split if `HALVES`, which
    /// must be [`Far::split`].
    #[inline(always)]
    pub(crate) fn sum<const HALVES: bool>(&self, samples: &[i32]) -> i64 {
        #[cfg(target_arch = "x86_64")]
        return x86::far_sum::<HALVES>(&self.lanes, samples);
        #[cfg(target_arch = "aarch64")]
        return aarch64::far_sum(&self.lanes, samples);
        #[allow(unreachable_code)]
        {
            let _ = samples;
            0
        }
    }
}

#[cfg(test)]
mod tests;
