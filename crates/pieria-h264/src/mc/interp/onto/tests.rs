use super::*;
use crate::mc::interp::{Whole, chroma, luma};

/// Marsaglia's xorshift.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// A reference plane of `pw` by `ph` samples, the lines it gives, and it held whole.
fn reference(noise: &mut Noise, (pw, ph): (usize, usize)) -> Vec<u8> {
    (0..pw * ph).map(|_| noise.next() as u8).collect()
}

/// What a block written straight must leave in a picture plane that held `before`: the
/// prediction `pred` (rows `pitch` apart) over the `w` by `w` samples from `first`, rows
/// `stride` apart, or its means with them, and every other sample as it was.
fn expected(
    before: &[u8],
    (first, stride): (usize, usize),
    (pred, pitch): (&[u8], usize),
    w: usize,
    mean: bool,
) -> Vec<u8> {
    let mut want = before.to_vec();
    for r in 0..w {
        for c in 0..w {
            let s = pred[r * pitch + c];
            let d = &mut want[first + r * stride + c];
            *d = if mean {
                ((u16::from(*d) + u16::from(s) + 1) >> 1) as u8
            } else {
                s
            };
        }
    }
    want
}

#[test]
fn luma_written_straight_is_the_prediction_at_every_fraction_and_place() {
    // Blocks inside the reference, on each edge, past each corner and at its very end, where
    // the filters' loads would pass the plane's last sample: every fraction of each, alone
    // and averaged over what the picture held.
    let size = (48usize, 40usize);
    let mut noise = Noise(0x9E37_79B9);
    let plane = reference(&mut noise, size);
    let lines = |y: usize| &plane[y * size.0..(y + 1) * size.0];
    let whole = Whole {
        data: &plane,
        first: 0,
        stride: size.0,
    };
    // The last three are where a block 4, 8 and 16 wide lies inside the plane with its
    // filters' reach, yet the 16 or 24 samples a row's load takes pass the plane's end.
    let places = [
        (8, 8),
        (0, 0),
        (32, 24),
        (44, 36),
        (3, 21),
        (28, 0),
        (36, 33),
        (36, 29),
        (28, 21),
    ];
    let (mut straight, mut refused) = (0, 0);
    for w in [16usize, 8, 4] {
        for (x, y) in places {
            let (x, y) = (x.min(size.0 - w), y.min(size.1 - w));
            for frac in 0..16 {
                // Vectors that keep the block inside, and ones that take it past each edge.
                for whole_part in [(0, 0), (-9, 2), (3, -11), (30, 27)] {
                    let mv = [4 * whole_part.0 + frac % 4, 4 * whole_part.1 + frac / 4];
                    let mut pred = [0u8; 256];
                    luma(&plane, size, (x, y), mv, (w, w), &mut pred);
                    for mean in [false, true] {
                        let stride = 16 + (noise.next() % 9) as usize;
                        let first = (noise.next() % 30) as usize;
                        let before: Vec<u8> = (0..first + 16 * stride)
                            .map(|_| noise.next() as u8)
                            .collect();
                        let mut picture = before.clone();
                        let to = Onto {
                            plane: &mut picture,
                            at: (first, stride),
                            mean,
                        };
                        let did = luma_straight((lines, Some(whole)), size, (x, y), mv, w, to);
                        // Only the mean of a quarter sample is refused: it is two means.
                        let quarter = frac % 4 % 2 == 1 || frac / 4 % 2 == 1;
                        assert_eq!(did, !(mean && quarter), "{w} at {x},{y} by {mv:?}");
                        if !did {
                            refused += 1;
                            assert_eq!(picture, before);
                            continue;
                        }
                        straight += 1;
                        let want = expected(&before, (first, stride), (&pred, 16), w, mean);
                        assert_eq!(picture, want, "{w} at {x},{y} by {mv:?}, mean {mean}");
                        // And the same with the reference read line by line.
                        let mut picture = before.clone();
                        let to = Onto {
                            plane: &mut picture,
                            at: (first, stride),
                            mean,
                        };
                        assert!(luma_straight((lines, None), size, (x, y), mv, w, to));
                        assert_eq!(picture, want, "{w} at {x},{y} by {mv:?}, by lines");
                    }
                }
            }
        }
    }
    assert_eq!((straight, refused), (3 * 9 * 4 * (16 + 4), 3 * 9 * 4 * 12));
}

#[test]
fn chroma_written_straight_is_the_prediction_at_every_fraction_and_place() {
    let size = (40usize, 24usize);
    let mut noise = Noise(0x5851_F42D);
    let plane = reference(&mut noise, size);
    let lines = |y: usize| &plane[y * size.0..(y + 1) * size.0];
    let whole = Whole {
        data: &plane,
        first: 0,
        stride: size.0,
    };
    let mut straight = 0;
    for w in [8usize, 4, 2] {
        for (x, y) in [(4, 4), (0, 0), (38, 22), (17, 9)] {
            let (x, y) = (x.min(size.0 - w), y.min(size.1 - w));
            for frac in 0..64 {
                for whole_part in [(0, 0), (-7, 1), (2, -9), (25, 14)] {
                    let mv = [8 * whole_part.0 + frac % 8, 8 * whole_part.1 + frac / 8];
                    let mut pred = [0u8; 64];
                    chroma(&plane, size, (x, y), mv, (w, w), &mut pred);
                    for mean in [false, true] {
                        let stride = 8 + (noise.next() % 9) as usize;
                        let first = (noise.next() % 30) as usize;
                        let before: Vec<u8> = (0..first + 8 * stride)
                            .map(|_| noise.next() as u8)
                            .collect();
                        let want = expected(&before, (first, stride), (&pred, 8), w, mean);
                        for held in [Some(whole), None] {
                            let mut picture = before.clone();
                            let to = Onto {
                                plane: &mut picture,
                                at: (first, stride),
                                mean,
                            };
                            assert!(chroma_straight((lines, held), size, (x, y), mv, w, to));
                            assert_eq!(picture, want, "{w} at {x},{y} by {mv:?}, mean {mean}");
                            straight += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(straight, 3 * 4 * 64 * 4 * 2 * 2);
}

#[test]
fn a_field_of_a_reference_is_read_every_other_line() {
    // The top and the bottom field of a plane held whole, as a field macroblock's reference
    // is: the rows a stride of two lines apart.
    let (pw, lines) = (40usize, 48usize);
    let mut noise = Noise(0x1357_9BDF);
    let plane = reference(&mut noise, (pw, lines));
    for bottom in [0usize, 1] {
        let field: Vec<u8> = (0..lines / 2)
            .flat_map(|y| plane[(2 * y + bottom) * pw..(2 * y + bottom + 1) * pw].to_vec())
            .collect();
        let size = (pw, lines / 2);
        let line = |y: usize| &plane[(2 * y + bottom) * pw..(2 * y + bottom + 1) * pw];
        let whole = Whole {
            data: &plane,
            first: bottom * pw,
            stride: 2 * pw,
        };
        for frac in 0..16 {
            let mv = [frac % 4 - 8, frac / 4 + 4];
            let mut pred = [0u8; 256];
            luma(&field, size, (16, 4), mv, (8, 8), &mut pred);
            let before = vec![9u8; 8 * 20];
            let mut picture = before.clone();
            let to = Onto {
                plane: &mut picture,
                at: (2, 20),
                mean: false,
            };
            assert!(luma_straight((line, Some(whole)), size, (16, 4), mv, 8, to));
            assert_eq!(picture, expected(&before, (2, 20), (&pred, 16), 8, false));
        }
    }
}

#[test]
fn a_block_that_does_not_fit_the_picture_or_is_not_square_is_left_to_the_caller() {
    let size = (48usize, 40usize);
    let mut noise = Noise(0x0F1E_2D3C);
    let plane = reference(&mut noise, size);
    let lines = |y: usize| &plane[y * size.0..(y + 1) * size.0];
    let before = vec![3u8; 15 * 20 + 15];
    for (w, stride) in [(16usize, 20usize), (8, 7), (5, 20), (32, 40)] {
        let mut picture = before.clone();
        let to = Onto {
            plane: &mut picture,
            at: (0, stride),
            mean: false,
        };
        assert!(!luma_straight((lines, None), size, (8, 8), [5, 6], w, to));
        let to = Onto {
            plane: &mut picture,
            at: (if w == 8 { 0 } else { before.len() }, stride),
            mean: false,
        };
        assert!(!chroma_straight((lines, None), size, (8, 8), [5, 6], w, to));
        assert_eq!(picture, before, "width {w}");
    }
}
