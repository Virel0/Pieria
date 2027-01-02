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
fn squared_differences_equal_their_twin() {
    fn all<const W: usize, const H: usize>() {
        // The most there is to add up, too.
        let most = [[[0; W]; H], [[255; W]; H]];
        for [a, b] in pairs::<W, H>().into_iter().chain([most]) {
            for at in sets() {
                assert_eq!(squares(at, &a, &b), pixels::squares_twin(&a, &b), "{at:?}");
            }
        }
    }
    all::<16, 16>();
    all::<16, 8>();
    all::<8, 16>();
    all::<8, 8>();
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
fn the_inverse_transform_equals_its_twin() {
    let mut noise = Noise(9);
    let check = |d: &[i32; 64], prediction: &[[u8; 8]; 8]| {
        let twin = transform::add_8x8(d, prediction);
        for at in sets() {
            assert_eq!(add_8x8(at, d, prediction), twin, "{at:?} {d:?}");
        }
    };
    // How many quarters of a coefficient a sum may have: nine where both its places are odd.
    let quarters = |p: usize| ((2 + p / 8 % 2) * (2 + p % 2)) as i32;
    // One alone as large as may be, either way.
    for p in 0..64 {
        for sign in [-1, 1] {
            let mut d = [0; 64];
            d[p] = sign * (4 * 32_704 / quarters(p));
            check(&d, &noise.samples());
        }
    }
    // And as many as have room together, from few large ones to many small ones.
    for n in 0..if cfg!(miri) { 20 } else { 2000 } {
        let (mut d, mut left) = ([0; 64], 4 * 32_704);
        for _ in 0..64 {
            let p = noise.next() as usize % 64;
            let most = (left / quarters(p)).min(32_704 >> (n % 12));
            if d[p] == 0 && most > 0 {
                d[p] = noise.next() as i32 % (2 * most + 1) - most;
                left -= d[p].abs() * quarters(p);
            }
        }
        check(&d, &noise.samples());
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

/// Edges of every strength and mix of strengths, at thresholds from the least to the most.
fn edges(noise: &mut Noise) -> Edge {
    let strong = noise.next().is_multiple_of(3);
    let most = [0, 1, 25][(noise.next() % 3) as usize];
    let four = [(); 4].map(|()| (noise.next() % (most + 2)) as i8 - 1);
    Edge {
        alpha: [4, 15, 80, 255][(noise.next() % 4) as usize],
        beta: [2, 6, 18][(noise.next() % 3) as usize],
        tc0: std::array::from_fn(|i| if strong { 0 } else { four[i / 4] }),
        strong,
    }
}

/// Runs a filter of the module's and its twin on the same lines, and gives whether they did any.
fn filtered<const W: usize, const H: usize>(
    (lines, e): (&[[u8; W]; H], &Edge),
    vector: fn(Level, &mut [[u8; W]; H], &Edge) -> bool,
    twin: fn(&mut [[u8; W]; H], &Edge) -> bool,
) -> bool {
    let mut expected = *lines;
    let any = twin(&mut expected, e);
    assert!(any || expected == *lines);
    for at in sets() {
        let mut out = *lines;
        assert_eq!(vector(at, &mut out, e), any, "{at:?} {e:?}");
        assert_eq!(out, expected, "{at:?} {e:?} {lines:?}");
    }
    any
}

#[test]
fn deblocking_filters_equal_their_twins() {
    let mut noise = Noise(5);
    let mut done = [0; 2];
    for _ in 0..if cfg!(miri) { 12 } else { 3000 } {
        let e = &edges(&mut noise);
        let any = [
            filtered(
                (&noise.samples(), e),
                luma_across,
                deblock::luma_across_twin,
            ),
            filtered((&noise.samples(), e), luma_down, deblock::luma_down_twin),
            filtered(
                (&noise.samples(), e),
                chroma_across,
                deblock::chroma_across_twin,
            ),
            filtered(
                (&noise.samples(), e),
                chroma_down,
                deblock::chroma_down_twin,
            ),
        ];
        for any in any {
            done[usize::from(any)] += 1;
        }
    }
    assert!(done.iter().all(|&n| n > 10), "{done:?}");
}
