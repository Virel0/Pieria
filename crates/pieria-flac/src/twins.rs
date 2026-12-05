//! The vector code beside its scalar twin, for the `flac_simd` fuzz target to compare (see
//! `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::crc::crc16_by_table;
use crate::simd::{Far, fold_crc16};

/// The CRC-16 of `data` by carry-less multiplication, if this processor has it and `data` is
/// long enough, and by the tables.
pub fn crc16(data: &[u8]) -> (Option<u16>, u16) {
    let folded =
        fold_crc16(data).map(|(bytes, tail)| crc16_by_table(tail, crc16_by_table(&bytes, 0)));
    (folded, crc16_by_table(data, 0))
}

/// The sum of `coefficients` (1 to 28, of 15 bits at most) times the last as many of
/// `samples` (of `depth` bits, 4 to 32), by the vector units if they take it (with `narrow`
/// saying whether the caller sums in 32 bits), and exactly; `samples` must be as many as the
/// coefficients rounded up to a multiple of eight.
pub fn far_sum(
    coefficients: &[i32],
    depth: u32,
    narrow: bool,
    samples: &[i32],
) -> (Option<i64>, i64) {
    let used = samples
        .get(samples.len().saturating_sub(coefficients.len())..)
        .unwrap_or_default();
    let exact = used
        .iter()
        .zip(coefficients)
        .map(|(&s, &c)| i64::from(s) * i64::from(c))
        .sum();
    let width = coefficients.len().next_multiple_of(8);
    let vector = Far::new(coefficients, depth, narrow)
        .filter(|_| samples.len() == width)
        .map(|far| {
            if far.split() {
                far.sum::<true>(samples)
            } else {
                far.sum::<false>(samples)
            }
        });
    (vector, exact)
}
