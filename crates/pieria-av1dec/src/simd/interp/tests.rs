//! The filters against their twins, at every position and width.

use pieria_av1_tables::SUBPEL_FILTERS;

use super::*;
use crate::simd::tests::Random;

/// A filter in plain Rust.
type Twin<T> = fn(&[T], Shape, &[i16; 8], Last, &mut [i16]);

/// Filters `data` both ways, across and down.
fn both<T: Source + std::fmt::Debug, const FIRST: usize, const N: usize>(
    data: &[T],
    taps: &[i16; 8],
    twin: Twin<T>,
    lasts: &[(u32, i32)],
) {
    for w in [2, 4, 8, 16, 32] {
        let stride = 40;
        for (h, step) in [(3, 1), (3, stride)] {
            let shape = Shape { w, stride, step };
            // The data ends with the last sample a filter reads.
            let end = (h - 1) * stride + (FIRST + N - 1) * step + w;
            let data = data.get(..end).unwrap();
            for &(shift, bias) in lasts {
                let last = Last { shift, bias };
                let (mut got, mut want) = (vec![0; w * h], vec![0; w * h]);
                T::filter::<FIRST, N>(data, shape, taps, last, &mut got);
                twin(data, shape, taps, last, &mut want);
                assert_eq!(got, want, "{shape:?} {taps:?} {last:?}");
            }
        }
    }
}

/// Every filter at every position over `data`.
fn every_filter<T: Source + std::fmt::Debug>(
    data: &[T],
    twins: [Twin<T>; 4],
    lasts: &[(u32, i32)],
) {
    let [six, eight, two, four] = twins;
    for (i, taps) in SUBPEL_FILTERS.as_chunks::<8>().0.iter().enumerate() {
        if cfg!(miri) && i % 13 != 5 {
            continue;
        }
        match i / 16 {
            0 | 1 => both::<T, 1, 6>(data, taps, six, lasts),
            2 => both::<T, 0, 8>(data, taps, eight, lasts),
            3 => both::<T, 3, 2>(data, taps, two, lasts),
            _ => both::<T, 2, 4>(data, taps, four, lasts),
        }
    }
}

/// The shifts and biases samples are filtered with when one filter runs.
const ONCE: [(u32, i32); 4] = [(3, 0), (3, 8192), (7, 0), (7, 8192)];

/// Numbers between `least` and `most`, both among them often.
fn numbers(seed: u64, least: i32, most: i32) -> impl Iterator<Item = i32> {
    let mut random = Random(seed);
    std::iter::repeat_with(move || match random.below(4) {
        0 => least,
        1 => most,
        _ => least + random.below((most - least + 1) as u64) as i32,
    })
    .take(40 * 12)
}

#[test]
fn samples_filtered_are_the_twins() {
    for seed in 1..if cfg!(miri) { 2 } else { 4 } {
        let bytes: Vec<u8> = numbers(seed, 0, 255).map(|v| v as u8).collect();
        let twins = [
            bytes_twin::<1, 6> as Twin<u8>,
            bytes_twin::<0, 8>,
            bytes_twin::<3, 2>,
            bytes_twin::<2, 4>,
        ];
        every_filter(&bytes, twins, &ONCE);
        let words: Vec<u16> = numbers(seed, 0, 1023).map(|v| v as u16).collect();
        let twins = [
            words_twin::<u16, 1, 6> as Twin<u16>,
            words_twin::<u16, 0, 8>,
            words_twin::<u16, 3, 2>,
            words_twin::<u16, 2, 4>,
        ];
        every_filter(&words, twins, &ONCE);
        // What a filter across leaves of samples of 10 bits.
        let mids: Vec<i16> = numbers(seed, -7161, 23530).map(|v| v as i16).collect();
        let twins = [
            words_twin::<i16, 1, 6> as Twin<i16>,
            words_twin::<i16, 0, 8>,
            words_twin::<i16, 3, 2>,
            words_twin::<i16, 2, 4>,
        ];
        every_filter(&mids, twins, &[(7, 8192), (11, 0)]);
    }
}

/// Blocks as wide and high as there are, so that the rows held come round several times.
#[test]
fn large_blocks_filtered_are_the_twins() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let (stride, last) = (136, Last { shift: 3, bias: 0 });
    let words: Vec<u16> = (0..stride * 136)
        .map(|_| random.below(1024) as u16)
        .collect();
    let bytes: Vec<u8> = words.iter().map(|&v| v as u8).collect();
    let sizes = [(4, 32), (8, 9), (12, 17), (64, 64), (128, 128)];
    for (w, h) in sizes.into_iter().take(if cfg!(miri) { 3 } else { 5 }) {
        for step in [1, stride] {
            let shape = Shape { w, stride, step };
            for taps in SUBPEL_FILTERS.as_chunks::<8>().0.iter().skip(5).step_by(16) {
                let (mut got, mut want) = (vec![0; w * h], vec![0; w * h]);
                u16::filter::<0, 8>(&words, shape, taps, last, &mut got);
                words_twin::<u16, 0, 8>(&words, shape, taps, last, &mut want);
                assert_eq!(got, want, "{shape:?} of {h} rows, {taps:?}");
                u8::filter::<0, 8>(&bytes, shape, taps, last, &mut got);
                bytes_twin::<0, 8>(&bytes, shape, taps, last, &mut want);
                assert_eq!(got, want, "{shape:?} of {h} rows, {taps:?}");
            }
        }
    }
}

/// The largest sum of bytes a filter makes and the least: 255 under every tap that adds and 0
/// under the others, and the other way round, for which the sums' lanes must have room.
#[test]
fn bytes_at_the_limits_of_a_sum_are_the_twins() {
    let (stride, w, h) = (40, 16, 2);
    for (i, taps) in SUBPEL_FILTERS.as_chunks::<8>().0.iter().enumerate() {
        if cfg!(miri) && i % 13 != 5 {
            continue;
        }
        for most in [true, false] {
            let under = |tap: i16| if (tap > 0) == most { 255 } else { 0 };
            for step in [1, stride] {
                // Each sample lies under the same tap for every sum: the taps go round in
                // eight samples across, or in eight rows down.
                let bytes: Vec<u8> = (0..stride * 12)
                    .map(|at| under(taps[(if step == 1 { at % stride } else { at / stride }) % 8]))
                    .collect();
                let shape = Shape { w, stride, step };
                for (shift, bias) in ONCE {
                    let last = Last { shift, bias };
                    let (mut got, mut want) = (vec![0; w * h], vec![0; w * h]);
                    u8::filter::<0, 8>(&bytes, shape, taps, last, &mut got);
                    bytes_twin::<0, 8>(&bytes, shape, taps, last, &mut want);
                    assert_eq!(got, want, "{taps:?} {most} {shape:?} {last:?}");
                }
            }
        }
    }
}
