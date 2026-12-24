//! Whole transforms on the lanes against those on the twins.

use pieria_core::Limits;

use crate::consts::{tx_height, tx_width};
use crate::plane::{Plane, Sample};
use crate::simd::tests::Random;
use crate::transform::{Coefs, Transform, exists, with_twin};

/// A plane of samples between 0 and `max`, both ends among them often.
fn samples<T: Sample>(random: &mut Random, max: i32) -> Plane<T> {
    let mut plane = Plane::of(64, 64, T::default(), &Limits::default()).unwrap();
    for y in 0..64 {
        for s in plane.row_mut(0, y, 64) {
            *s = T::new(match random.below(8) {
                0 => 0,
                1 => max,
                _ => random.below(max as u64 + 1) as i32,
            });
        }
    }
    plane
}

/// Compares every size and type at `bit_depth`; gives how many blocks lanes of 16 bits did.
fn compare<T: Sample>(random: &mut Random, bit_depth: u32) -> usize {
    let mut narrow = 0;
    let to = samples::<T>(random, (1 << bit_depth) - 1);
    for (tx_size, tx_type) in (0..19).flat_map(|size| (0..16).map(move |kind| (size, kind))) {
        if !exists(tx_size, tx_type) {
            continue;
        }
        let tr = Transform {
            tx_size,
            tx_type,
            lossless: false,
            bit_depth,
        };
        let (w, h) = (tx_width(tx_size).min(32), tx_height(tx_size).min(32));
        let (rows, cols) = (1 + random.below(h as u64), 1 + random.below(w as u64));
        let limit = 1i64 << (bit_depth + 7);
        let magnitude = 1i64 << random.below(u64::from(bit_depth) + 8);
        let mut coefs = Coefs::new();
        for _ in 0..1 + random.below(24) {
            let value = random.below(2 * magnitude as u64) as i64 - magnitude;
            let value = value.clamp(-limit, limit - 1) as i32;
            // A place chosen twice would count twice in the sum of the magnitudes, as it may.
            coefs.set(
                random.below(rows) as usize,
                random.below(cols) as usize,
                value,
            );
        }
        for lanes_of_16 in [true, false] {
            if let Some([vector, twin]) = with_twin(&tr, &coefs, &to, lanes_of_16) {
                assert!(vector == twin, "{tr:?} {coefs:?}");
                narrow += usize::from(lanes_of_16);
            }
        }
    }
    narrow
}

#[test]
fn the_lanes_give_what_the_twins_do() {
    let mut random = Random(0x9b05_688c_2b3e_6c1f);
    let mut narrow = 0;
    for _ in 0..if cfg!(miri) { 1 } else { 60 } {
        narrow += compare::<u8>(&mut random, 8) + compare::<u16>(&mut random, 10);
    }
    assert!(narrow > 100, "{narrow}");
}
