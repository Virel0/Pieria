//! The code for wider instructions against its twin, bit for bit, where this processor has the
//! instructions; elsewhere both are the twin and these check nothing more.

use crate::filter::BANDS;
use crate::twins;

/// A sequence of numbers that looks random enough, from `seed`.
fn numbers(seed: u32) -> impl Iterator<Item = u32> {
    let mut x = seed;
    std::iter::repeat_with(move || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        x
    })
}

#[test]
fn the_filter_bank_matches_its_twin() {
    for seed in 0..64 {
        let mut n = numbers(seed);
        // Subband samples of every size, zero, tiny and huge among them.
        let mut slot = || -> [f32; BANDS] {
            std::array::from_fn(|_| {
                let v = n.next().unwrap_or(0);
                let e = (v >> 24) as i32 % 48 - 30;
                (v as i32 >> 8) as f32 * 2f32.powi(e) / 8_388_608.0
            })
        };
        let before: Vec<[f32; BANDS]> = (0..seed % 20).map(|_| slot()).collect();
        let slots: Vec<[f32; BANDS]> = (0..16).map(|_| slot()).collect();
        for perfect in [false, true] {
            let (wide, twin) = twins::synthesis(&before, &slots, perfect);
            if let Some(wide) = wide {
                let bits = |v: &[f32]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&wide), bits(&twin), "{seed} {perfect}");
            }
        }
    }
}
