//! Runs pieria-dts's synthesis filter bank compiled for wider instructions and its twin on any
//! bytes and checks they agree, bit for bit: the bytes give the filter, a number of slots to
//! run through first, and the subband samples, as 32-bit floats. Where the processor lacks the
//! instructions, only the twin runs. A NaN equals any NaN: which NaN an operation on two of
//! them gives depends on the order of its operands, which the compiler may swap, and no
//! subband sample the decoder makes is NaN.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_dts::twins;

const BANDS: usize = 32;

fuzz_target!(|data: &[u8]| {
    let Some((&[flags, before], rest)) = data.split_first_chunk::<2>() else {
        return;
    };
    let mut words = rest
        .chunks(4)
        .map(|c| f32::from_bits(c.iter().fold(0u32, |w, &b| w << 8 | u32::from(b))));
    let mut slot = || -> [f32; BANDS] { std::array::from_fn(|_| words.next().unwrap_or(0.0)) };
    let before: Vec<[f32; BANDS]> = (0..before % 20).map(|_| slot()).collect();
    let slots: Vec<[f32; BANDS]> = (0..16).map(|_| slot()).collect();
    let (wide, twin) = twins::synthesis(&before, &slots, flags & 1 == 1);
    if let Some(wide) = wide {
        assert!(
            wide.len() == twin.len()
                && wide
                    .iter()
                    .zip(&twin)
                    .all(|(x, y)| x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan())
        );
    }
});
