//! The interpolation filters' sums (8.5.2.4): each sample made from eight, one for each tap,
//! as the specification words it ([`worded`]), and as the vector code adds them: for samples of
//! 8 bits in 16 bits ([`plain`]), for those above in 32 ([`by_rows`]). [`super::walk`] has the
//! vector code's way over a block.
//!
//! The sum of eight samples of 8 bits times their taps runs from about -14,000 to 46,500,
//! more than 16 bits hold with a sign; started 16,384 up it stays within 16 bits without
//! one ([`START`]), and the vector code and its twin ([`plain`]) add in 16 bits that wrap.

use crate::picture::Sample;

/// A block to filter one way: each sample of `out` from eight of `src`, `step` apart, the
/// first of them at the sample's own place.
pub(crate) struct Block<'a, T> {
    /// The samples to filter, rows `src_stride` apart.
    pub(crate) src: &'a [T],
    pub(crate) src_stride: usize,
    /// 1 to filter across, `src_stride` to filter down.
    pub(crate) step: usize,
    pub(crate) taps: &'a [i16; 8],
    /// Where the block goes, rows `out_stride` apart.
    pub(crate) out: &'a mut [T],
    pub(crate) out_stride: usize,
    /// Its width and height.
    pub(crate) size: [usize; 2],
}

/// The sums as the specification words them: `Round2( sum, 7 )`, held to the samples'
/// range, which ends at `max`.
pub(crate) fn worded<T: Sample>(block: Block<'_, T>, max: i32) {
    let [w, h] = block.size;
    for (y, out) in block
        .out
        .chunks_mut(block.out_stride.max(1))
        .take(h)
        .enumerate()
    {
        for (x, out) in out.iter_mut().take(w).enumerate() {
            let mut sum = 64;
            for (k, &tap) in block.taps.iter().enumerate() {
                let at = y * block.src_stride + x + k * block.step;
                sum += block.src.get(at).copied().unwrap_or_default().get() * i32::from(tap);
            }
            *out = T::of((sum >> 7).clamp(0, max));
        }
    }
}

/// The same sums a row at a time, each tap's products added over the row in 32 bits: the
/// twin of the vector code for samples above 8 bits, which a compiler turns into vector
/// instructions too, though slower ones.
pub(crate) fn by_rows<T: Sample>(block: Block<'_, T>, max: i32) {
    let [w, h] = block.size;
    let mut sums = [0i32; 64];
    let Some(sums) = sums.get_mut(..w) else {
        return worded(block, max);
    };
    for (y, out) in block
        .out
        .chunks_mut(block.out_stride.max(1))
        .take(h)
        .enumerate()
    {
        sums.fill(64);
        for (k, &tap) in block.taps.iter().enumerate() {
            if tap == 0 {
                continue;
            }
            let from = block.src.get(y * block.src_stride + k * block.step..);
            for (sum, &s) in sums.iter_mut().zip(from.unwrap_or_default()) {
                *sum += s.get() * i32::from(tap);
            }
        }
        for (out, &sum) in out.iter_mut().zip(sums.iter()) {
            *out = T::of((sum >> 7).clamp(0, max));
        }
    }
}

/// What the sums of 16 bits start at for samples of 8 bits: the rounding, and 16,384 that
/// keeps every sum above 0, as a sum may come to -14,000; 128 is taken off again once the
/// sum is shifted. Sums up to 46,500 stay under 65,536 with it, so they wrap nowhere they
/// shouldn't.
pub(crate) const START: u16 = 64 + (128 << 7);

/// One row of the sums for samples of 8 bits in 16 bits, a place at a time: `out` from
/// the samples of `row` `step` apart. The twin of the vector code.
#[inline]
pub(crate) fn plain_row(row: &[u8], step: usize, taps: &[i16; 8], out: &mut [u8]) {
    for (x, out) in out.iter_mut().enumerate() {
        let mut sum = START;
        for (k, &tap) in taps.iter().enumerate() {
            let sample = u16::from(row.get(x + k * step).copied().unwrap_or(0));
            sum = sum.wrapping_add(sample.wrapping_mul(tap as u16));
        }
        *out = (sum >> 7).saturating_sub(128).min(255) as u8;
    }
}

/// One row of the sums for samples above 8 bits, a place at a time: `out`, held to `max`,
/// from the samples of `row` `step` apart.
#[inline]
pub(crate) fn wide_row(row: &[u16], step: usize, taps: &[i16; 8], max: i32, out: &mut [u16]) {
    for (x, out) in out.iter_mut().enumerate() {
        let mut sum = 64;
        for (k, &tap) in taps.iter().enumerate() {
            let sample = row.get(x + k * step).copied().unwrap_or(0);
            sum += i32::from(sample) * i32::from(tap);
        }
        *out = (sum >> 7).clamp(0, max) as u16;
    }
}

/// The sums for a block of samples of 8 bits in 16 bits, a place at a time.
pub(crate) fn plain(block: Block<'_, u8>) {
    let [w, h] = block.size;
    for (y, out) in block
        .out
        .chunks_mut(block.out_stride.max(1))
        .take(h)
        .enumerate()
    {
        let row = block.src.get(y * block.src_stride..).unwrap_or_default();
        plain_row(
            row,
            block.step,
            block.taps,
            out.get_mut(..w).unwrap_or_default(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::filters::SUBPEL_FILTERS;

    #[test]
    fn no_filter_s_taps_pass_what_16_bits_hold() {
        let most = SUBPEL_FILTERS.as_flattened().iter();
        let most = most
            .map(|taps| taps.iter().map(|t| t.abs()).sum::<i16>())
            .max()
            .unwrap();
        assert_eq!(most, 236);
        assert!(i32::from(most) * 128 + 64 <= i32::from(i16::MAX));
        assert!(
            SUBPEL_FILTERS
                .as_flattened()
                .iter()
                .all(|taps| taps.iter().sum::<i16>() == 128)
        );
    }

    #[test]
    fn two_taps_products_fit_16_bits_with_a_sign() {
        // Each pair of taps, as SSE4.1 multiplies them with two samples of 8 bits: bytes
        // with a sign, bar the 128 of a whole sample's filter, which isn't run there.
        let filters = SUBPEL_FILTERS.as_flattened().iter();
        for taps in filters.filter(|taps| !taps.contains(&128)) {
            for pair in taps.as_chunks::<2>().0 {
                assert!(pair.iter().all(|t| (-128..128).contains(t)), "{taps:?}");
                let up: i32 = pair.iter().map(|&t| i32::from(t.max(0))).sum();
                let down: i32 = pair.iter().map(|&t| i32::from(t.min(0))).sum();
                assert!(up * 255 <= 32767 && down * 255 >= -32768, "{taps:?}");
            }
        }
    }

    #[test]
    fn eight_places_at_once_are_the_sums_as_worded() {
        let mut seed = 0x0DDB_1A5E_5BAD_5EEDu64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 33) as usize
        };
        for round in 0..if cfg!(miri) { 16 } else { 2000 } {
            // Flat, extreme and noisy samples by turns.
            let stride = 80;
            let src: Vec<u8> = (0..stride * 80)
                .map(|_| [0, 255, next() as u8, 128][(next() % 4) & (round % 4)])
                .collect();
            let taps = &SUBPEL_FILTERS[next() % 4][next() % 16];
            let size = [
                [4, 8, 16, 32, 64][next() % 5],
                [4, 8, 16, 32, 64][next() % 5],
            ];
            let step = [1, stride][round % 2];
            let out_stride = size[0] + next() % 3;
            let block = |out| Block {
                src: &src,
                src_stride: stride,
                step,
                taps,
                out,
                out_stride,
                size,
            };
            let len = out_stride * size[1];
            let (mut wanted, mut vector, mut plain) =
                (vec![7u8; len], vec![7u8; len], vec![7u8; len]);
            worded(block(&mut wanted), 255);
            crate::simd::eight_tap(block(&mut vector));
            super::plain(block(&mut plain));
            assert_eq!(vector, plain, "round {round}");
            assert_eq!(plain, wanted, "round {round}");
        }
    }

    #[test]
    fn rows_that_end_with_the_block_are_filtered_alike() {
        // The rows between a filter across and one down are as wide as the block, and
        // the block goes into a plane much wider: the samples of the last places end short
        // of a whole register, and nothing beside the block may change.
        let mut seed = 0x5EED_0F7A_95ED_B10Cu64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 33) as usize
        };
        for round in 0..if cfg!(miri) { 16 } else { 2000 } {
            let size = [
                [4, 8, 16, 32, 64][next() % 5],
                [4, 8, 16, 32, 64][next() % 5],
            ];
            let stride = size[0];
            let step = [1, stride][round % 2];
            let rows = size[1] + if step == 1 { 0 } else { 7 };
            let short = if step == 1 { 7 } else { 0 };
            let src: Vec<u8> = (0..stride * rows + short).map(|_| next() as u8).collect();
            let taps = &SUBPEL_FILTERS[next() % 4][1 + next() % 15];
            let out_stride = size[0] + 40;
            let block = |out| Block {
                src: &src,
                src_stride: stride,
                step,
                taps,
                out,
                out_stride,
                size,
            };
            let len = out_stride * size[1];
            let (mut wanted, mut vector, mut plain) =
                (vec![7u8; len], vec![7u8; len], vec![7u8; len]);
            worded(block(&mut wanted), 255);
            crate::simd::eight_tap(block(&mut vector));
            super::plain(block(&mut plain));
            assert_eq!(vector, plain, "round {round}: {size:?}, step {step}");
            assert_eq!(plain, wanted, "round {round}: {size:?}, step {step}");
        }
    }

    #[test]
    fn samples_above_8_bits_are_filtered_as_worded() {
        // Rows that end with the block and rows much wider, at 10 and 12 bits, every sample
        // of the block's surroundings left alone.
        let mut seed = 0x71DE_5A3B_1E5D_0A7Cu64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 33) as usize
        };
        for round in 0..if cfg!(miri) { 16 } else { 4000 } {
            let max = [1023, 4095][next() % 2];
            let size = [
                [4, 8, 16, 32, 64, 5][next() % 6],
                [4, 8, 16, 32, 64, 3][next() % 6],
            ];
            let stride = size[0] + [0, 16][next() % 2];
            let step = [1, stride][round % 2];
            let rows = size[1] + if step == 1 { 0 } else { 7 };
            let short = if step == 1 { 7 } else { 0 };
            let src: Vec<u16> = (0..stride * rows + short)
                .map(|_| [0, max, next() as u16 & max, 512][(next() % 4) & (round / 2 % 4)])
                .collect();
            let taps = &SUBPEL_FILTERS[next() % 4][next() % 16];
            let out_stride = size[0] + 40;
            let block = |out| Block {
                src: &src,
                src_stride: stride,
                step,
                taps,
                out,
                out_stride,
                size,
            };
            let len = out_stride * size[1];
            let (mut wanted, mut vector, mut plain) =
                (vec![7u16; len], vec![7u16; len], vec![7u16; len]);
            worded(block(&mut wanted), i32::from(max));
            crate::simd::eight_tap_wide(block(&mut vector), i32::from(max));
            super::by_rows(block(&mut plain), i32::from(max));
            assert_eq!(vector, plain, "round {round}: {size:?}, step {step}");
            assert_eq!(plain, wanted, "round {round}: {size:?}, step {step}");
        }
    }
}
