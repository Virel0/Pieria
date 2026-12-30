//! The kernels that take whole blocks and lines of samples.

use super::*;

/// Samples of `depth` bits in lines of `stride`: any, or the least and the most.
fn samples(noise: &mut Noise, count: usize, depth: u32) -> Vec<u16> {
    let extreme = noise.next().is_multiple_of(4);
    let most = (1 << depth) - 1;
    (0..count)
        .map(|_| match noise.next() {
            v if extreme => most * (v & 1),
            v => v & most,
        })
        .map(|v| v as u16)
        .collect()
}

#[test]
fn what_a_prediction_leaves_is_the_twins() {
    let mut noise = Noise(31);
    for k in 0..64usize {
        // Each row of the Hadamard matrix at full scale, with samples of 10 bits.
        let sign = |x: usize, y: usize| ((x & k) ^ (y & (k >> 3))).count_ones() % 2;
        let block = std::array::from_fn(|y| {
            std::array::from_fn(|x| if sign(x, y) == 0 { 1023 } else { -1023 })
        });
        let all: Vec<u32> = sets().iter().map(|&at| hadamard(at, &block)).collect();
        assert!(all.iter().all(|&sum| sum == 64 * 1023), "{k}: {all:?}");
    }
    for round in 0..rounds() {
        let n = [8, 16, 32, 64][round % 4];
        let depth = [8, 10][round / 4 % 2];
        let strides = [(); 3].map(|()| n + noise.next() as usize % 9);
        let [source, a, b] = strides.map(|stride| samples(&mut noise, stride * n, depth));
        let narrow: Vec<u8> = source.iter().map(|&v| v as u8).collect();
        let means = [
            Lines::from(&a, strides[1], [0; 2]),
            Lines::from(&b, strides[2], [0; 2]),
        ];
        let mut residual = vec![0; n * n];
        for (i, r) in residual.iter_mut().enumerate() {
            let (x, y) = (i % n, i / n);
            let mean = (a[y * strides[1] + x] + b[y * strides[2] + x] + 1) >> 1;
            *r = source[y * strides[0] + x] as i16 - mean as i16;
        }
        let each: Vec<u32> = (0..n * n / 64)
            .map(|k| {
                let (x, y) = (k % (n / 8) * 8, k / (n / 8) * 8);
                pixels::hadamard_twin(&std::array::from_fn(|j| {
                    std::array::from_fn(|i| residual[(y + j) * n + x + i])
                }))
            })
            .collect();
        let wanted = [each.iter().sum(), each.iter().copied().max().unwrap()];
        for at in sets() {
            let words = Lines::from(&source, strides[0], [0; 2]);
            assert_eq!(left_words(at, words, means, n), wanted, "{n} by {at:?}");
            if depth == 8 {
                let bytes = Lines::from(&narrow, strides[0], [0; 2]);
                assert_eq!(left_bytes(at, bytes, means, n), wanted, "{n} by {at:?}");
            }
        }
    }
}

#[test]
fn blocks_sums_of_differences_are_the_twins() {
    let mut noise = Noise(37);
    for round in 0..rounds() {
        let (n, high) = (
            [8, 16, 32, 64, 12][round % 5],
            1 + noise.next() as usize % 64,
        );
        let strides = [(); 2].map(|()| n + noise.next() as usize % 9);
        let [a, b] = strides.map(|stride| {
            let samples = samples(&mut noise, stride * high, 8);
            samples.iter().map(|&v| v as u8).collect::<Vec<_>>()
        });
        let [a, b] = [
            Lines::from(&a, strides[0], [0; 2]),
            Lines::from(&b, strides[1], [0; 2]),
        ];
        let whole = pixels::sad_twin(a, b, [n, high], u64::MAX);
        for most in [u64::MAX, u64::from(whole), u64::from(whole) / 2, 0] {
            for at in sets() {
                let sum = sad(at, a, b, [n, high], most);
                let same = sum == pixels::sad_twin(a, b, [n, high], most);
                assert!(same, "{n}x{high} up to {most}, {at:?}");
            }
        }
    }
}

#[test]
fn sums_over_blocks_of_ten_bits_are_the_twins() {
    let mut noise = Noise(61);
    for round in 0..rounds() {
        let n = [8, 16, 32, 64, 12][round % 5];
        let high = 1 + noise.next() as usize % 64;
        let strides = [(); 2].map(|()| n + noise.next() as usize % 9);
        // The largest differences there are, or any.
        let [a, b] = if round / 5 % 4 == 0 {
            [vec![0; strides[0] * 64], vec![1023; strides[1] * 64]]
        } else {
            strides.map(|stride| samples(&mut noise, stride * 64, 10))
        };
        let [from, other] = [
            Lines::from(&a, strides[0], [0; 2]),
            Lines::from(&b, strides[1], [0; 2]),
        ];
        let whole = pixels::sad_twin(from, other, [n, high], u64::MAX);
        for most in [u64::MAX, u64::from(whole), u64::from(whole) / 2, 0] {
            let wanted = pixels::sad_twin(from, other, [n, high], most);
            for at in sets() {
                let sum = sad_deep(at, from, other, [n, high], most);
                assert_eq!(sum, wanted, "{n}x{high} up to {most}, {at:?}");
            }
        }
        let n = if n == 12 { 4 } else { n };
        let wanted: u64 = (0..n * n)
            .map(|i| {
                i64::from(a[i / n * strides[0] + i % n]) - i64::from(b[i / n * strides[1] + i % n])
            })
            .map(|d| (d * d) as u64)
            .sum();
        for at in sets() {
            assert_eq!(squares_deep(at, from, other, n), wanted, "{n}, {at:?}");
        }
    }
}

#[test]
fn sample_offsets_are_the_twins() {
    let mut noise = Noise(41);
    for round in 0..rounds() {
        let count = 1 + noise.next() as usize % 64;
        // Few values, so that neighbours are often alike, the range's ends, or any.
        let few = [0, 1, 2, 127, 128, 129, 254, 255];
        let mut line = || -> Vec<u8> {
            let value = |v: u32| match round % 3 {
                0 => few[v as usize % 8],
                1 => 100 + (v % 3) as u8,
                _ => v as u8,
            };
            (0..count).map(|_| value(noise.next())).collect()
        };
        let [source, here, a, b] = [line(), line(), line(), line()];
        let by = [(); 4].map(|()| noise.next() as i8);
        for at in sets() {
            let sums = sorted(at, &source, &here, [&a, &b]);
            assert_eq!(sums, sao::sorted_twin(&source, &here, [&a, &b]), "{at:?}");
            let (mut out, mut wanted) = (vec![7; count], vec![7; count]);
            offset(at, &here, [&a, &b], by, &mut out);
            sao::offset_twin(&here, [&a, &b], by, 8, &mut wanted);
            assert_eq!(out, wanted, "{count} by {by:?}, {at:?}");
        }
    }
}

#[test]
fn lines_turned_are_columns() {
    let mut noise = Noise(43);
    for n in [4, 8, 16, 32] {
        // And nothing past the block.
        let from = samples(&mut noise, n * n + 5, 10);
        for at in sets() {
            let mut block = from.clone();
            turn(at, n, &mut block);
            for (i, &v) in block.iter().enumerate() {
                let place = if i < n * n { i % n * n + i / n } else { i };
                assert_eq!(v, from[place], "{i} of {n}, {at:?}");
            }
        }
    }
}

#[test]
fn squared_differences_are_the_twins() {
    let mut noise = Noise(47);
    for round in 0..rounds() {
        let n = [4, 8, 16, 32, 64][round % 5];
        let stride = n + noise.next() as usize % 9;
        let from = samples(&mut noise, stride * n, 8);
        let from: Vec<u8> = from.iter().map(|&v| v as u8).collect();
        let other = samples(&mut noise, n * n, 8);
        let wanted: u64 = (0..n * n)
            .map(|i| i64::from(from[i / n * stride + i % n]) - i64::from(other[i]))
            .map(|d| (d * d) as u64)
            .sum();
        for at in sets() {
            let blocks = (
                Lines::from(&from, stride, [0; 2]),
                Lines::from(&other, n, [0; 2]),
            );
            assert_eq!(squares(at, blocks.0, blocks.1, n), wanted, "{n}, {at:?}");
        }
    }
}

#[test]
fn levels_are_gathered_in_the_scans_order() {
    let mut noise = Noise(53);
    for round in 0..rounds() {
        let few = round % 4;
        let mut number = || match noise.next() {
            v if v as usize % 4 < few => 0,
            v => v as i16,
        };
        let lines: [[i16; 4]; 4] = std::array::from_fn(|_| std::array::from_fn(|_| number()));
        for scan in 0..3 {
            let order = scan::positions(scan);
            let wanted = order.map(|[x, y]| lines[usize::from(y)][usize::from(x)]);
            let there = (0..16).map(|n| u32::from(wanted[n] != 0) << n).sum();
            for at in sets() {
                let found = gathered(at, lines.each_ref(), scan);
                assert_eq!(found, (wanted, there), "scan {scan}, {at:?}");
            }
        }
        for at in sets() {
            assert_eq!(gathered(at, [&[0; 4]; 4], 0), ([0; 16], 0));
        }
    }
}

#[test]
fn blocks_of_ten_bits_are_interpolated_as_the_twins_do() {
    let mut noise = Noise(59);
    let filters = filters();
    for round in 0..rounds() {
        let (width, height) = (
            [4, 8, 12, 16, 24, 32, 34, 64][round % 8],
            2 + 2 * (noise.next() as usize % 9),
        );
        let taps = &filters[noise.next() as usize % filters.len()];
        // Lines that end with the last sample a filter reads, or somewhat later.
        let long = width + 7 + noise.next() as usize % 9;
        let from = samples(&mut noise, long * (height + 7), 10);
        let lines: Vec<&[u16]> = from.chunks_exact(long).collect();
        let narrow: Vec<&[u16]> = lines.iter().map(|line| &line[7..]).collect();
        let [mut across, mut down] = [(); 2].map(|()| vec![0; width * height]);
        inter::across_twin(&lines, taps, 2, width, &mut across);
        inter::down_twin(&narrow, taps, 2, width, &mut down);
        for at in sets() {
            let mut out = vec![1; width * height];
            across_deep(at, &lines, taps, width, &mut out);
            assert_eq!(out, across, "{width}x{height} by {taps:?}, {at:?}");
            down_deep(at, &narrow, taps, width, &mut out);
            assert_eq!(out, down, "{width}x{height} by {taps:?}, {at:?}");
        }
    }
}

#[test]
fn what_the_look_ahead_asks_of_blocks_is_the_twins() {
    let mut noise = Noise(43);
    for _ in 0..rounds() {
        let strides = [(); 2].map(|()| 10 + noise.next() as usize % 9);
        let [a, b] = strides.map(|stride| {
            let samples = samples(&mut noise, 9 * stride + 10, 8);
            samples.iter().map(|&v| v as u8).collect::<Vec<u8>>()
        });
        let (a, b) = (
            Lines::from(&a, strides[0], [0; 2]),
            Lines::from(&b, strides[1], [0; 2]),
        );
        let all = sets().into_iter().map(|at| {
            let sums = (sad8(at, a, b), squares8(at, a, b));
            (sums, near8(at, a, b), spread8(at, a))
        });
        let all: Vec<_> = all.collect();
        assert!(all.windows(2).all(|w| w[0] == w[1]), "{all:?}");
    }
}
