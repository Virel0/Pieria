//! Runs pieria-h264's vector code and its scalar twin on any bytes and checks they agree, bit
//! for bit: a vertical edge's 16 rows of 8 samples turned into 8 lanes of 16 for the
//! deblocking filter, and back; and the 4x4 inverse transform added to a prediction, for
//! coefficients of 16 bits, as scaled coefficients are.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_h264::twins;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let mut bytes = data.iter().copied().cycle();
    let rows: twins::Rows =
        std::array::from_fn(|_| std::array::from_fn(|_| bytes.next().unwrap_or(0)));
    let (lanes, twin, [back, back_twin]) = twins::transposes(&rows);
    assert_eq!(lanes, twin);
    assert_eq!(back, rows);
    assert_eq!(back_twin, rows);
    let d: [i32; 16] = std::array::from_fn(|_| {
        let pair = [bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)];
        i32::from(i16::from_le_bytes(pair))
    });
    let px: [[u8; 4]; 4] =
        std::array::from_fn(|_| std::array::from_fn(|_| bytes.next().unwrap_or(0)));
    let (vector, scalar) = twins::idct4_add(&d, &px);
    assert_eq!(vector, scalar);
});
