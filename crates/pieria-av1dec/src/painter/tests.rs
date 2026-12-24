//! The bits of [`Decoded`] against the specification's flags.

use super::*;
use crate::craft::Rng;

/// `BlockDecoded` of a plane, from -1 on both ways.
type Flags = [[bool; DECODED_SIDE]; DECODED_SIDE];

fn same(decoded: &Decoded, plane: usize, flags: &Flags, side: [usize; 2]) {
    for (y, row) in (-1..).zip(&flags[..side[1] + 2]) {
        for (x, &flag) in (-1..).zip(&row[..side[0] + 2]) {
            assert_eq!(decoded.get(plane, y, x), flag, "plane {plane} ({x}, {y})");
        }
    }
}

#[test]
fn the_blocks_decoded_are_those_the_specification_lists() {
    let mut random = Rng::new(9);
    let mut decoded = Decoded::new();
    for _ in 0..500 {
        for plane in 0..3 {
            let side = [(); 2].map(|()| 8usize << random.below(3));
            let left = [(); 2].map(|()| random.below(40) as usize);
            // `clear_block_decoded_flags( )`, 5.11.3.
            let mut flags: Flags = [[false; DECODED_SIDE]; DECODED_SIDE];
            for y in -1..=side[1] as i32 {
                for x in -1..=side[0] as i32 {
                    let above = y < 0 && x < left[0] as i32;
                    let before = x < 0 && y < left[1] as i32;
                    flags[(y + 1) as usize][(x + 1) as usize] = above || before;
                }
            }
            flags[side[1] + 1][0] = false;
            decoded.clear(plane, side, left);
            same(&decoded, plane, &flags, side);
            for _ in 0..6 {
                let size = [(); 2].map(|()| 1usize << random.below(5));
                let at = [0, 1].map(|i| random.below((side[i]) as u64) as usize);
                decoded.set(plane, at, size);
                for row in flags.iter_mut().skip(at[1] + 1).take(size[1]) {
                    row.iter_mut()
                        .skip(at[0] + 1)
                        .take(size[0])
                        .for_each(|v| *v = true);
                }
                same(&decoded, plane, &flags, side);
            }
        }
    }
}
