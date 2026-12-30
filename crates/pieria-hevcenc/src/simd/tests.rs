//! The vector code against its twins, bit for bit, on noise, on flat samples and on the
//! largest differences there are.

use super::*;

mod blocks;

/// A small deterministic generator (xorshift).
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 >> 7
    }
}

fn rounds() -> usize {
    if cfg!(miri) { 20 } else { 2000 }
}

#[test]
fn hadamard_sums_are_the_twins() {
    let mut noise = Noise(3);
    let levels = sets();
    let check = |block: [[i16; 8]; 8]| {
        let all: Vec<u32> = levels.iter().map(|&at| hadamard(at, &block)).collect();
        assert!(all.windows(2).all(|w| w[0] == w[1]), "{block:?}: {all:?}");
    };
    // Each row of the Hadamard matrix at full scale, which fills one lane to the most there
    // is, and differences of any samples.
    for k in 0..64usize {
        let sign = |x: usize, y: usize| ((x & k) ^ (y & (k >> 3))).count_ones() % 2;
        check(std::array::from_fn(|y| {
            std::array::from_fn(|x| if sign(x, y) == 0 { 255 } else { -255 })
        }));
    }
    for _ in 0..rounds() {
        let kind = noise.next() % 3;
        check(std::array::from_fn(|_| {
            std::array::from_fn(|_| match kind {
                0 => (noise.next() % 511) as i16 - 255,
                1 => 255 - 510 * (noise.next() & 1) as i16,
                _ => (noise.next() % 5) as i16 - 2,
            })
        }));
    }
}

#[test]
fn sums_of_differences_are_the_twins() {
    let mut noise = Noise(9);
    for round in 0..rounds() {
        let count = [4, 8, 16, 32, 0, 1, 7, 12, 31, 64, 70][round % 11];
        let extreme = round % 5 == 0;
        let byte = |n: &mut Noise| {
            if extreme {
                255 * (n.next() & 1) as u8
            } else {
                n.next() as u8
            }
        };
        let a: Vec<u8> = (0..count + round % 2).map(|_| byte(&mut noise)).collect();
        let b: Vec<u8> = (0..count).map(|_| byte(&mut noise)).collect();
        let sums: Vec<u32> = sets().into_iter().map(|at| apart(at, &a, &b)).collect();
        assert!(
            sums.windows(2).all(|w| w[0] == w[1]),
            "{a:?} {b:?}: {sums:?}"
        );
    }
}

#[test]
fn the_forward_transforms_lines_are_the_twins() {
    let mut noise = Noise(5);
    for round in 0..rounds() / 10 {
        let n = [4, 8, 16, 32][round % 4];
        // Residuals of 8 and 10 bits, first-pass numbers, and the largest there are.
        let most = [255, 1023, 32767, 32767][round / 4 % 4];
        let extreme = round / 16 % 3 == 2;
        let from: Vec<i16> = (0..n * n)
            .map(|_| {
                let v = (noise.next() % (2 * most + 1)) as i32 - most as i32;
                if extreme {
                    most as i32 * (1 - 2 * (v & 1))
                } else {
                    v
                }
            })
            .map(|v| v as i16)
            .collect();
        for shift in [1, 2, 6, 11, 16] {
            let all: Vec<Vec<i16>> = sets()
                .into_iter()
                .map(|at| {
                    let mut to = vec![7; n * n];
                    along(at, n, shift, &from, &mut to);
                    to
                })
                .collect();
            assert!(all.windows(2).all(|w| w[0] == w[1]), "{n} by {shift}");
        }
    }
}

#[test]
fn the_forward_transform_is_the_twins() {
    let mut noise = Noise(11);
    for round in 0..rounds() / 10 {
        let n = [4, 8, 16, 32][round % 4];
        let (depth, most) = [(8, 255), (10, 1023)][round / 4 % 2];
        let residual: Vec<i16> = (0..n * n)
            .map(|_| match round % 3 {
                0 => most - 2 * most * (noise.next() & 1) as i16,
                _ => (noise.next() % (2 * most as u32 + 1)) as i16 - most,
            })
            .collect();
        let all: Vec<Vec<i16>> = sets()
            .into_iter()
            .map(|at| {
                let (mut block, mut scratch) = (residual.clone(), vec![0; n * n]);
                forward(at, n, depth, &mut block, &mut scratch);
                block
            })
            .collect();
        assert!(all.windows(2).all(|w| w[0] == w[1]), "{n} at {depth} bits");
    }
}

/// The filters there are, chroma's in the middle of eight taps.
fn filters() -> Vec<[i32; 8]> {
    let luma = crate::tables::LUMA_TAPS.iter().skip(1);
    let chroma = crate::tables::CHROMA_TAPS.iter().skip(1);
    let chroma = chroma.map(|&[a, b, c, d]| [0, 0, a, b, c, d, 0, 0]);
    let all = luma.copied().chain(chroma);
    all.map(|taps| taps.map(i32::from)).collect()
}

#[test]
fn blocks_are_interpolated_as_the_twins_do() {
    let mut noise = Noise(17);
    let filters = filters();
    for round in 0..rounds() / 2 {
        let width = [4, 8, 10, 16, 18, 32, 34, 64, 66, 2, 13][round % 11];
        let height = [4, 8, 10, 16, 18, 7][noise.next() as usize % 6];
        let taps = &filters[round % filters.len()];
        // Lines that end where the filter's samples do, or up to 16 samples later.
        let long = width + 7 + noise.next() as usize % 17;
        let extreme = round % 5 == 0;
        let samples: Vec<u8> = (0..long * (height + 7))
            .map(|_| match noise.next() {
                v if extreme => 255 * (v & 1) as u8,
                v => v as u8,
            })
            .collect();
        let lines: Vec<&[u8]> = samples.chunks_exact(long).collect();
        let short: Vec<&[u8]> = lines.iter().map(|l| &l[..width + round % 2]).collect();
        let words: Vec<i16> = (0..width * (height + 7))
            .map(|_| match noise.next() {
                v if extreme => [i16::MIN, i16::MAX][(v & 1) as usize],
                v => v as i16,
            })
            .collect();
        let all: Vec<[Vec<i16>; 3]> = sets()
            .into_iter()
            .map(|at| {
                let mut out = [(); 3].map(|()| vec![7; width * height]);
                across(at, &lines, taps, width, &mut out[0]);
                down(at, &short, taps, width, &mut out[1]);
                down_again(at, &words, taps, width, &mut out[2]);
                out
            })
            .collect();
        for w in all.windows(2) {
            for (way, (a, b)) in w[0].iter().zip(&w[1]).enumerate() {
                assert!(a == b, "{width}x{height}, {taps:?}, way {way}");
            }
        }
    }
}

/// A residual of `n` lines of `n`: noise within `most`, or that in some lines or columns, or a
/// slope.
fn residual(noise: &mut Noise, n: usize, most: i32) -> Vec<i16> {
    let kind = noise.next() % 5;
    let mask = noise.next();
    (0..n * n)
        .map(|i| {
            let (x, y) = (i % n, i / n);
            let any = (noise.next() % (2 * most as u32 + 1)) as i32 - most;
            match kind {
                0 if mask >> (y % 16) & 1 != 0 => 0,
                1 if mask >> (x % 16) & 1 != 0 => 0,
                2 => (x as i32 - y as i32) * most / n as i32,
                3 => most * (1 - 2 * (any & 1)),
                _ => any,
            }
        })
        .map(|v| v as i16)
        .collect()
}

#[test]
fn levels_are_the_whole_transforms() {
    let mut noise = Noise(23);
    for round in 0..rounds() * 2 {
        let n = [4, 8, 16, 32][round % 4];
        let depth = [8, 10][round / 4 % 2];
        let quantiser = crate::transform::Quantiser {
            qp: noise.next() % (52 + 6 * (depth - 8)),
            depth,
            round: [171, 341][round / 8 % 2],
            bare: false,
        };
        // About as much as leaves a few levels, or none, or any.
        let near = (1 << (quantiser.qp / 6).min(9)) * [1, 2, 4, 1000][round / 16 % 4];
        let block = residual(&mut noise, n, near.clamp(1, (1 << depth) - 1));
        // As levels, and as the coefficients that levels are chosen for.
        for step in [quantiser.step(n), quantiser.coefficients(n).0] {
            let mut whole = block.clone();
            let mut scratch = vec![0; n * n];
            transform::forward_twin(n, depth, &mut whole, &mut scratch);
            let any = step.twin(&mut whole);
            for at in sets() {
                let mut ours = block.clone();
                let left = levels(at, (n, depth), &step, &mut ours, &mut scratch);
                assert_eq!(left, any, "{n} at {quantiser:?}, {at:?}");
                assert!(!any || ours == whole, "{n} at {quantiser:?}, {at:?}");
            }
        }
    }
}

#[test]
fn the_way_back_is_the_twins() {
    let mut noise = Noise(29);
    for round in 0..rounds() * 2 {
        let n = [4, 8, 16, 32][round % 4];
        let depth = [8, 10][round / 4 % 2];
        // Coefficients in one corner of any size, few or all of them, up to the largest.
        let (wide, high) = (noise.next() as usize % n + 1, noise.next() as usize % n + 1);
        let (one_in, most) = (1 + noise.next() % 6, 1 << (noise.next() % 16));
        let block: Vec<i16> = (0..n * n)
            .map(|i| {
                let inside = i % n < wide && i / n < high && noise.next().is_multiple_of(one_in);
                let any = (noise.next() % (2 * most + 1)) as i32 - most as i32;
                if inside {
                    any.clamp(-32768, 32767) as i16
                } else {
                    0
                }
            })
            .collect();
        let shift = noise.next() % 12;
        let by = Scale {
            by: crate::tables::LEVEL_SCALE[round % 6],
            down: 7u32.saturating_sub(shift),
            up: shift.saturating_sub(7),
        };
        let all: Vec<[Vec<i16>; 2]> = sets()
            .into_iter()
            .map(|at| {
                let [mut scaled, mut back] = [block.clone(), block.clone()];
                scale(at, &by, &mut scaled);
                inverse(at, n, depth, &mut back, &mut vec![0; n * n]);
                [scaled, back]
            })
            .collect();
        assert!(all.windows(2).all(|w| w[0] == w[1]), "{n}: {by:?}");
    }
}

#[test]
fn the_way_back_from_the_largest_numbers_is_the_twins() {
    let mut noise = Noise(31);
    let same = |n: usize, block: &[i16], what: &str| {
        for depth in [8, 10] {
            let mut wanted = block.to_vec();
            transform::inverse_twin(n, depth, &mut wanted, &mut vec![0; n * n]);
            for at in sets() {
                // What an earlier block left in the scratch space doesn't count.
                let (mut back, mut scratch) = (block.to_vec(), vec![77; n * n]);
                inverse(at, n, depth, &mut back, &mut scratch);
                assert!(back == wanted, "{n} at {depth} bits from {what}, by {at:?}");
            }
        }
    };
    for n in [4, 8, 16, 32] {
        // The signs that make the sums of one place as large as they come, both ways.
        for place in (0..n).step_by(if cfg!(miri) { n } else { 1 }) {
            let sign = |k: usize| transform::WIDE[k * 32 / n][place] < 0;
            for turned in [false, true] {
                let block: Vec<i16> = (0..n * n)
                    .map(|i| sign(i % n) ^ sign(i / n) ^ turned)
                    .map(|less| if less { i16::MIN } else { i16::MAX })
                    .collect();
                same(n, &block, &format!("signs of {place}"));
            }
        }
        // Every count of lines and of columns that hold something.
        for corner in (0..=n * n).step_by(if cfg!(miri) { n * n / 2 + 1 } else { 1 }) {
            let (wide, high) = (corner % n + 1, (corner / n + 1).min(n));
            let block: Vec<i16> = (0..n * n)
                .map(|i| (noise.next() as i16, i % n < wide && i / n < high))
                .map(|(v, inside)| if inside { v } else { 0 })
                .collect();
            same(n, &block, &format!("{wide}x{high}"));
        }
        same(n, &vec![0; n * n], "nothing");
    }
}
