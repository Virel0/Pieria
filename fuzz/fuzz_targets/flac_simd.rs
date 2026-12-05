//! Runs pieria-flac's vector code and its scalar twin on any bytes and checks they agree, bit
//! for bit: the CRC-16 of the bytes, folded by carry-less multiplication and by the tables;
//! and linear prediction's far sums, by the vector units and exactly, for coefficients, depths
//! and samples the bytes pick.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_flac::twins;

/// `bits` bits of `word`, as a signed number.
fn signed(word: u32, bits: u32) -> i32 {
    ((word << (32 - bits)) as i32) >> (32 - bits)
}

fuzz_target!(|data: &[u8]| {
    let (folded, tables) = twins::crc16(data);
    if let Some(folded) = folded {
        assert_eq!(folded, tables);
    }
    let [order, depth, precision, flags, rest @ ..] = data else {
        return;
    };
    let order = usize::from(order % 28) + 1;
    let depth = u32::from(depth % 29) + 4;
    let precision = u32::from(precision % 15) + 1;
    let narrow = flags & 1 == 1;
    let mut words = rest
        .chunks(4)
        .map(|c| c.iter().fold(0u32, |w, &b| w << 8 | u32::from(b)));
    let coefficients: Vec<i32> = (0..order)
        .map(|_| signed(words.next().unwrap_or(0), precision))
        .collect();
    // Samples as wide as the depth, or at its extremes where the flags say.
    let top = ((1i64 << (depth - 1)) - 1) as i32;
    let samples: Vec<i32> = (0..order.next_multiple_of(8))
        .map(|i| match (flags >> 1 & 3, i % 2) {
            (1, _) => top,
            (2, _) => -top - 1,
            (3, 0) => top,
            (3, _) => -top - 1,
            _ => signed(words.next().unwrap_or(0), depth),
        })
        .collect();
    let (vector, exact) = twins::far_sum(&coefficients, depth, narrow, &samples);
    if let Some(vector) = vector {
        assert_eq!(vector, exact);
    }
});
