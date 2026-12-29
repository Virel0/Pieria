//! The loops against their twins.

use super::*;
use crate::simd::tests::Random;

/// `n` numbers between `least` and `most`, both among them often.
fn numbers(random: &mut Random, n: usize, least: i32, most: i32) -> Vec<i32> {
    let mut one = || match random.below(5) {
        0 => least,
        1 => most,
        _ => least + random.below((most - least + 1) as u64) as i32,
    };
    (0..n).map(|_| one()).collect()
}

#[test]
fn the_wiener_filter_is_its_twin() {
    let mut random = Random(0x6a09_e667_f3bc_c908);
    for round in 0..if cfg!(miri) { 8 } else { 600 } {
        let len = 1 + random.below(64) as usize;
        // The furthest the coded taps go.
        let mut tap =
            |least: i64, most: i64| (least + random.below((most - least + 1) as u64) as i64) as i16;
        let (a, b, c) = match round % 4 {
            0 => (-5, -23, -17),
            1 => (10, 8, 46),
            _ => (tap(-5, 10), tap(-23, 8), tap(-17, 46)),
        };
        let taps = [a, b, c, 128 - 2 * (a + b + c)];
        for depth in [8, 10] {
            let words: Vec<u16> = numbers(&mut random, 70, 0, (1 << depth) - 1)
                .iter()
                .map(|&v| v as u16)
                .collect();
            let offset = 1 << (depth + 3);
            let across = Wiener {
                taps,
                shift: 3,
                low: -offset,
                high: ((1i32 << (depth + 5)) - 1 - i32::from(offset)) as i16,
                bias: 0,
            };
            let lines: [&[u16]; 7] = std::array::from_fn(|t| &words[t..t + len]);
            let (mut got, mut want) = (vec![0; len], vec![0; len]);
            seven_taps(lines, across, &mut got);
            seven_taps_twin(lines, across, &mut want);
            assert_eq!(got, want, "{across:?}");
            let mids: Vec<i16> =
                numbers(&mut random, 7 * len, across.low.into(), across.high.into())
                    .iter()
                    .map(|&v| v as i16)
                    .collect();
            let down = Wiener {
                taps,
                shift: 11,
                low: 0,
                high: (1 << depth) - 1,
                bias: if depth > 8 { 1 << 14 } else { 0 },
            };
            let lines: [&[i16]; 7] = std::array::from_fn(|t| &mids[t * len..][..len]);
            seven_taps(lines, down, &mut got);
            seven_taps_twin(lines, down, &mut want);
            assert_eq!(got, want, "{down:?}");
        }
    }
}

#[test]
fn the_wiener_filter_takes_lines_longer_than_its_row_and_shorter() {
    let mut random = Random(0xbb67_ae85_84ca_a73b);
    let by = Wiener {
        taps: [-5, 8, 46, 30],
        shift: 3,
        low: -2048,
        high: 6143,
        bias: 0,
    };
    for len in 1..=64 {
        let words: Vec<u16> = numbers(&mut random, 80, 0, 255)
            .iter()
            .map(|&v| v as u16)
            .collect();
        // As a block's rows lie in the window they are filtered from: each line goes on past
        // the row.
        let lines: [&[u16]; 7] = std::array::from_fn(|t| &words[t..t + 64]);
        let (mut got, mut want) = (vec![0; len], vec![0; len]);
        seven_taps(lines, by, &mut got);
        seven_taps_twin(lines, by, &mut want);
        assert_eq!(got, want, "{len}");
        // A line that ends within the row's last eight, where the others go on: what the
        // lines all hold is filtered as the twin does it.
        let short = len
            .saturating_sub(1 + len % 3)
            .max(1)
            .next_multiple_of(8)
            .min(64);
        let mut lines = lines;
        lines[len % 7] = &words[len % 7..len % 7 + short];
        let held = short.min(len);
        let (mut got, mut want) = (vec![0; len], vec![0; len]);
        seven_taps(lines, by, &mut got);
        seven_taps_twin(lines, by, &mut want);
        assert_eq!(got[..held], want[..held], "{len} {short}");
    }
}

#[test]
fn noise_is_scaled_and_rounded_as_listed() {
    let mut random = Random(0x3c6e_f372_fe94_f82b);
    for len in 0..40 {
        for shift in 8..=11 {
            let scales: Vec<u8> = numbers(&mut random, len + 9, 0, 255)
                .iter()
                .map(|&v| v as u8)
                .collect();
            let noise: Vec<i16> = numbers(&mut random, len + 11, -512, 511)
                .iter()
                .map(|&v| v as i16)
                .collect();
            let row: Vec<u16> = numbers(&mut random, len, 0, 1023)
                .iter()
                .map(|&v| v as u16)
                .collect();
            let mut got = row.clone();
            add_noise(
                &mut got,
                &scales,
                &noise,
                Adding {
                    shift,
                    low: 64,
                    high: 940,
                },
            );
            for (i, (&s, &got)) in row.iter().zip(&got).enumerate() {
                let product = i32::from(scales[i]) * i32::from(noise[i]);
                let sum = i32::from(s) + ((product + (1 << (shift - 1))) >> shift);
                assert_eq!(i32::from(got), sum.clamp(64, 940));
            }
        }
    }
}
