//! The interpolation filters' sums (8.5.2.4): each sample made from eight, one for each tap,
//! as the specification words it ([`worded`]) and on lanes of eight samples of 8 bits
//! ([`EightTap`]).
//!
//! In 16 bits the sum of eight samples of 8 bits times their taps doesn't fit: the taps of a
//! filter come to 128, some below 0, and a sum may pass 46,000. With 128 taken from each
//! sample it does: a sample is then 128 at most either way, and the taps' magnitudes come
//! to 236 at most, so the sum stays within 30,208. As the taps come to 128, the 128 taken
//! from each sample is 128 less in the result, which is put back after the rounding.

use crate::picture::{Sample, first_eight, put_eight};
use crate::simd::{Job, Lanes};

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

/// The same sums a row at a time, each tap's products added over the row, which a compiler
/// turns into vector instructions of 32 bits: what samples above 8 bits are filtered with.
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

impl Job for Block<'_, u8> {
    #[inline(always)]
    fn run<V: Lanes>(self, has: V::Has) {
        let splat = |v: i16| V::splat(has, v);
        let (middle, round, low, high) = (splat(128), splat(64), splat(0), splat(255));
        let [w, h] = self.size;
        for (y, out) in self
            .out
            .chunks_mut(self.out_stride.max(1))
            .take(h)
            .enumerate()
        {
            let row = self.src.get(y * self.src_stride..).unwrap_or_default();
            for (i, out) in out
                .get_mut(..w)
                .unwrap_or_default()
                .chunks_mut(8)
                .enumerate()
            {
                let mut sum = round;
                for (k, &tap) in self.taps.iter().enumerate() {
                    if tap != 0 {
                        let from = row.get(i * 8 + k * self.step..).unwrap_or_default();
                        // Eight samples where the row has them, which is all but at its end.
                        let lanes = match from.first_chunk() {
                            Some(eight) => V::from_bytes(has, eight),
                            None => V::from_bytes(has, &first_eight(from)),
                        };
                        sum = sum.plus(lanes.minus(middle).times(tap));
                    }
                }
                let made = sum.shr(7).plus(middle).larger(low).smaller(high);
                put_eight(out, made.bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simd;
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
    fn eight_places_at_once_are_the_sums_as_worded() {
        let mut seed = 0x0DDB_1A5E_5BAD_5EEDu64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 33) as usize
        };
        for round in 0..2000 {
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
            simd::run(block(&mut vector));
            simd::twin(block(&mut plain));
            assert_eq!(vector, plain, "round {round}");
            assert_eq!(plain, wanted, "round {round}");
        }
    }
}
