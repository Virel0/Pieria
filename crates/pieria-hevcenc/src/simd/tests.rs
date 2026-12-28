//! The vector code against its twins, bit for bit, on noise, on flat samples and on the
//! largest differences there are.

use super::*;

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
