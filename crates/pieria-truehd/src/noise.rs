//! The pseudo-random values a substream's matrices add: two dither channels in substreams with
//! the restart sync word 0x31EA, and noise from a table in those with 0x31EB. Both come from a
//! 23-bit register the restart header seeds and that moves on by 16 bits a sample (dither) or 8
//! bits a table entry (noise). US 6,611,212 gives the register's length, the 16 bits a sample
//! and the two 8-bit dither values; the exact update, where the values are taken from, the
//! noise table and how matrices index it were observed by decoding crafted streams with ffmpeg
//! as a black box (`docs/observations/truehd-decoding.md`).

/// The register's 23 bits.
const MASK: u32 = (1 << 23) - 1;

/// The noise each table index gives, read out of ffmpeg's decoder by seeding the register so
/// that the first index was each value in turn.
const NOISE: [i8; 256] = [
    30, 51, 22, 54, 3, 7, -4, 38, 14, 55, 46, 81, 22, 58, -3, 2, //
    52, 31, -7, 51, 15, 44, 74, 30, 85, -17, 10, 33, 18, 80, 28, 62, //
    10, 32, 23, 69, 72, 26, 35, 17, 73, 60, 8, 56, 2, 6, -2, -5, //
    51, 4, 11, 50, 66, 76, 21, 44, 33, 47, 1, 26, 64, 48, 57, 40, //
    38, 16, -10, -28, 92, 22, -18, 29, -10, 5, -13, 49, 19, 24, 70, 34, //
    61, 48, 30, 14, -6, 25, 58, 33, 42, 60, 67, 17, 54, 17, 22, 30, //
    67, 44, -9, 50, -11, 43, 40, 32, 59, 82, 13, 49, -14, 55, 60, 36, //
    48, 49, 31, 47, 15, 12, 4, 65, 1, 23, 29, 39, 45, -2, 84, 69, //
    0, 72, 37, 57, 27, 41, -15, -16, 35, 31, 14, 61, 24, 0, 27, 24, //
    16, 41, 55, 34, 53, 9, 56, 12, 25, 29, 53, 5, 20, -20, -8, 20, //
    13, 28, -3, 78, 38, 16, 11, 62, 46, 29, 21, 24, 46, 65, 43, -23, //
    89, 18, 74, 21, 38, -12, 19, 12, -19, 8, 15, 33, 4, 57, 9, -8, //
    36, 35, 26, 28, 7, 83, 63, 79, 75, 11, 3, 87, 37, 47, 34, 40, //
    39, 19, 20, 42, 27, 34, 39, 77, 13, 42, 59, 64, 45, -1, 32, 37, //
    45, -5, 53, -6, 7, 36, 50, 23, 6, 32, 9, -21, 18, 71, 27, 52, //
    -25, 31, 35, 42, -1, 68, 63, 52, 26, 43, 66, 37, 41, 25, 40, 70, //
];

/// The most noise values an access unit draws: the next power of two above its samples.
pub(crate) const MAX_NOISE: usize = 256;

/// The two dither values for the next sample, as 8-bit numbers taken from bits 15 to 22 and 7
/// to 14 of the register, and the register moved on by 16 bits.
#[inline(always)]
pub(crate) fn dither(seed: &mut u32) -> (i32, i32) {
    let r = *seed;
    let first = i32::from((r >> 15) as u8 as i8);
    let second = i32::from((r >> 7) as u8 as i8);
    let out = (r >> 7) & 0xFFFF;
    *seed = ((r << 16) ^ out ^ (out << 5)) & MASK;
    (first, second)
}

/// An access unit's noise: `len` table values (a power of two, at most [`MAX_NOISE`]), each
/// indexed by bits 15 to 22 of the register, which moves on by 8 bits a value.
pub(crate) fn fill(seed: &mut u32, noise: &mut [i32; MAX_NOISE], len: usize) {
    let mut r = *seed;
    for value in noise.iter_mut().take(len) {
        let index = (r >> 15) & 0xFF;
        *value = i32::from(NOISE.get(index as usize).copied().unwrap_or(0));
        r = ((r << 8) ^ index ^ (index << 5)) & MASK;
    }
    *seed = r;
}

/// Where matrix `matrix` of `count` (counted in the order they are applied) takes its noise
/// for sample `sample` of the access unit: the last matrix takes every third value from the
/// second on, the one before every fifth from the third on, and so on, wrapping at `len`.
#[inline(always)]
pub(crate) fn index(matrix: usize, count: usize, sample: usize, len: usize) -> usize {
    let j = count.saturating_sub(matrix + 1);
    (j + 1 + sample * (2 * j + 3)) & (len.max(1) - 1)
}

#[cfg(test)]
mod tests;
