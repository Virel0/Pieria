//! The code for wider instructions against its twin, bit for bit, where this processor has the
//! instructions; elsewhere both are the twin and these check nothing more.

use crate::allocation::BINS;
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
fn the_transform_matches_its_twin() {
    for seed in 0..64 {
        let mut n = numbers(seed);
        // Coefficients and delays of every size, zero, tiny and huge among them.
        let mut value = || {
            let v = n.next().unwrap_or(0);
            let e = (v >> 24) as i32 % 40 - 30;
            (v as i32 >> 8) as f32 * 2f32.powi(e) / 8_388_608.0
        };
        let x: [f32; 256] = std::array::from_fn(|_| value());
        let delay: [f32; 256] = std::array::from_fn(|_| value());
        for short in [false, true] {
            let (wide, twin) = twins::imdct(&x, short, &delay);
            if let Some(wide) = wide {
                let bits = |v: &[f32]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&wide.0), bits(&twin.0), "{seed} {short}");
                assert_eq!(bits(&wide.1), bits(&twin.1), "{seed} {short}");
            }
        }
    }
}

#[test]
fn mantissas_match_their_twin() {
    let mut decoded = 0;
    for seed in 0..256 {
        let mut n = numbers(seed);
        let mut next = || n.next().unwrap_or(0);
        // Mostly pointers of single mantissas, so a group code past its range ends few runs.
        let bap: [u8; BINS] = std::array::from_fn(|_| match (next() >> 24) as u8 {
            k @ 0..16 => k,
            k => 3 + k % 13 / 4 * 2 + k % 2 * 7,
        });
        let exponents: [u8; BINS] = std::array::from_fn(|_| (next() >> 24) as u8 % 25);
        let start = (next() >> 26) as usize;
        let end = start + (next() >> 24) as usize % (BINS - start);
        // Enough bytes for 16 bits a bin, whatever the pointers.
        let data: Vec<u8> = (0..BINS * 2 + 8).map(|_| (next() >> 24) as u8).collect();
        let seed_dither = (seed % 2 == 0).then_some(seed);
        let (wide, twin) = twins::mantissas(
            &data,
            seed as usize % 8,
            &bap,
            &exponents,
            (start, end),
            seed_dither,
        );
        decoded += usize::from(twin.is_ok());
        if let Some(wide) = wide {
            let bits = |r: &twins::Read| {
                r.as_ref()
                    .map(|(v, at)| (v.iter().map(|f| f.to_bits()).collect::<Vec<_>>(), *at))
                    .map_err(Clone::clone)
            };
            assert_eq!(bits(&wide), bits(&twin), "{seed}");
        }
    }
    // Errors are compared too, but many runs must decode.
    assert!(decoded >= 32, "{decoded}");
}
