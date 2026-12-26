//! The vector code against its twins, bit for bit, on noise, on flat blocks and on the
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

    /// Samples of any value, of 0 and 255 alone, or near one value.
    fn samples<const W: usize, const H: usize>(&mut self) -> [[u8; W]; H] {
        let kind = self.next() % 3;
        std::array::from_fn(|_| {
            std::array::from_fn(|_| match kind {
                0 => self.next() as u8,
                1 => 255 * (self.next() & 1) as u8,
                _ => 100 + (self.next() % 5) as u8,
            })
        })
    }
}

/// Blocks whose difference is a row of the Hadamard matrix at full scale, which adds up to
/// the most a lane has to hold, and noise.
fn pairs<const W: usize, const H: usize>() -> Vec<[[[u8; W]; H]; 2]> {
    let mut noise = Noise(1);
    let mut out: Vec<_> = (0..64usize)
        .map(|k| {
            let sign = |x: usize, y: usize| ((x & k) ^ (y & (k >> 3))).count_ones() % 2;
            let a = std::array::from_fn(|y| std::array::from_fn(|x| 255 * sign(x, y) as u8));
            [a, a.map(|row: [u8; W]| row.map(|s| 255 - s))]
        })
        .collect();
    out.extend((0..200).map(|_| [noise.samples(), noise.samples()]));
    // Miri is slow, and any of them reads and writes what the others do.
    out.into_iter()
        .step_by(if cfg!(miri) { 37 } else { 1 })
        .collect()
}

#[test]
fn differences_within_a_plane_are_the_twins() {
    for [a, b] in pairs::<8, 8>() {
        let plane: Vec<u8> = b
            .iter()
            .flat_map(|line| [&[9; 5], &line[..], &[7; 19]].concat())
            .collect();
        for at in sets() {
            assert_eq!(
                sad_plane(at, &a, &plane, 5, 32),
                pixels::sad_twin(&a, &b.each_ref())
            );
            // Lines that aren't there are of zeros.
            for start in [5, 5 + 32 * 6, plane.len()] {
                let sum = pixels::sad_plane_twin(&a, &plane, start, 32);
                assert_eq!(sad_plane(at, &a, &plane, start, 32), sum, "{at:?}");
            }
        }
    }
}

fn measures<const W: usize, const H: usize>() {
    for [a, b] in pairs::<W, H>() {
        for at in sets() {
            let rows = b.each_ref();
            assert_eq!(sad(at, &a, &rows), pixels::sad_twin(&a, &rows), "{at:?}");
            assert_eq!(satd(at, &a, &b), pixels::satd_twin(&a, &b), "{at:?}");
            // From within longer lines, up to a limit that is met or not.
            let whole = pixels::sad_twin(&a, &rows);
            let lines: [[u8; 32]; H] = std::array::from_fn(|y| {
                std::array::from_fn(|x| {
                    x.checked_sub(5)
                        .map_or(9, |x| b[y].get(x).map_or(7, |&s| s))
                })
            });
            let lines = lines.each_ref().map(|line| line.as_slice());
            for limit in [0, whole / 3, whole, whole + 1] {
                let sum = sad_within(at, &a, &lines, 5, limit);
                assert_eq!(sum, pixels::sad_within_twin(&a, &lines, 5, limit), "{at:?}");
                assert!(
                    if limit > whole {
                        sum == whole
                    } else {
                        sum >= limit
                    },
                    "{at:?}"
                );
            }
            let eights = pixels::satd_8x8_twin(&a, &b);
            assert_eq!(satd_8x8(at, &a, &b), eights, "{at:?}");
        }
    }
}

#[test]
fn measures_equal_their_twins() {
    measures::<16, 16>();
    measures::<16, 8>();
    measures::<8, 16>();
    measures::<8, 8>();
    for y in pairs::<16, 16>()
        .into_iter()
        .flatten()
        .chain([[[255; 16]; 16]])
    {
        for at in sets() {
            assert_eq!(sums(at, &y), pixels::sums_twin(&y), "{at:?}");
        }
    }
    for [a, b] in pairs::<4, 4>() {
        for at in sets() {
            assert_eq!(satd_4x4(at, &a, &b), pixels::satd_4x4_twin(&a, &b));
        }
    }
}

#[test]
fn half_samples_equal_their_twins() {
    let mut noise = Noise(2);
    for (width, height) in [
        (16, 16),
        (16, 8),
        (8, 16),
        (8, 8),
        (18, 18),
        (18, 10),
        (10, 18),
    ] {
        for _ in 0..if cfg!(miri) { 2 } else { 100 } {
            let lines: [[u8; 32]; interp::TAKEN] = noise.samples();
            let lines = lines.each_ref();
            let lines = &lines[..height + 5];
            for of in [Half::Across, Half::Down, Half::Centre] {
                let mut twin = Plane::default();
                interp::half_twin(of, lines, &mut twin);
                for at in sets() {
                    let mut out = Plane::default();
                    half(at, of, lines, width, &mut out);
                    for (out, twin) in out.iter().zip(&twin).take(height) {
                        assert_eq!(
                            out[..width],
                            twin[..width],
                            "{width}x{height} {of:?} {at:?}"
                        );
                    }
                }
            }
        }
    }
}

/// The largest residuals, and any.
fn residuals<const N: usize>() -> Vec<[[i16; N]; N]> {
    let apart = |[a, b]: [[[u8; N]; N]; 2]| pixels::residual(&a, &b);
    pairs::<N, N>().into_iter().map(apart).collect()
}

#[test]
fn forward_transforms_equal_their_twins() {
    for at in sets() {
        for r in residuals() {
            assert_eq!(
                forward_4x4(at, &r),
                transform::forward_4x4_twin(&r),
                "{at:?}"
            );
        }
        for r in residuals() {
            assert_eq!(
                forward_8x8(at, &r),
                transform::forward_8x8_twin(&r),
                "{at:?}"
            );
        }
    }
}

#[test]
fn levels_equal_their_twins() {
    // Every value a coefficient can have, at each shift, by the ends of the multipliers' range.
    for at in sets() {
        for w in (i16::MIN..=i16::MAX - 15).step_by(if cfg!(miri) { 4096 } else { 16 }) {
            let w: [i16; 16] = std::array::from_fn(|i| w + i as i16);
            for bits in [15, 17, 20, 24] {
                for by in [2893, 13107] {
                    let rounding = ((1 << bits) / 3, bits);
                    let by = [by; 16];
                    let twin = quant::levels_twin(&w, &by, rounding);
                    assert_eq!(levels(at, &w, &by, rounding), twin, "{at:?}");
                }
            }
        }
    }
}
