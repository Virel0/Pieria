//! Runs pieria-ac3's code compiled for wider instructions and its twin on any bytes and checks
//! they agree, bit for bit: the inverse transform of coefficients and a delay the bytes give,
//! long and short; and mantissas read from the bytes with the bit allocation pointers,
//! exponents, bins and dither they pick, every value and error alike. Where the processor
//! lacks the instructions, only the twin runs. A NaN equals any NaN: which NaN an operation on
//! two of them gives depends on the order of its operands, which the compiler may swap, and no
//! coefficient the decoder makes is NaN.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_ac3::twins;

const BINS: usize = 256;

/// Whether `a` and `b` hold the same bits, a NaN matching any NaN.
fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan())
}

fuzz_target!(|data: &[u8]| {
    let Some((&[flags, start, span, skip], rest)) = data.split_first_chunk::<4>() else {
        return;
    };
    if flags & 1 == 1 {
        let mut words = rest
            .chunks(4)
            .map(|c| f32::from_bits(c.iter().fold(0u32, |w, &b| w << 8 | u32::from(b))));
        let x: [f32; BINS] = std::array::from_fn(|_| words.next().unwrap_or(0.0));
        let delay: [f32; BINS] = std::array::from_fn(|_| words.next().unwrap_or(0.0));
        let (wide, twin) = twins::imdct(&x, flags & 2 == 2, &delay);
        if let Some(wide) = wide {
            assert!(same(&wide.0, &twin.0) && same(&wide.1, &twin.1));
        }
        return;
    }
    // A pointer and an exponent from each of the first bytes, then the mantissas' bits, with
    // room for 16 of them a bin.
    let start = usize::from(start);
    let end = start + usize::from(span) % (BINS - start + 1);
    let bap: [u8; BINS] = std::array::from_fn(|i| rest.get(i).map_or(0, |b| b & 15));
    let exponents: [u8; BINS] = std::array::from_fn(|i| rest.get(i).map_or(0, |b| (b >> 4) % 25));
    let mut bits = rest.get(BINS..).unwrap_or_default().to_vec();
    bits.resize(bits.len().max(2 * BINS + 1), 0);
    let seed = (flags & 2 == 2).then(|| u32::from(flags) << 24 | u32::from(skip));
    let (wide, twin) =
        twins::mantissas(&bits, usize::from(skip % 8), &bap, &exponents, (start, end), seed);
    if let Some(wide) = wide {
        let seen = |r: &twins::Read| {
            r.as_ref()
                .map(|(v, at)| (v.iter().map(|f| f.to_bits()).collect::<Vec<_>>(), *at))
                .map_err(Clone::clone)
        };
        assert_eq!(seen(&wide), seen(&twin));
    }
});
