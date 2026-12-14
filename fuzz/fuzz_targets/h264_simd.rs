//! Runs pieria-h264's vector code and its scalar twin on any bytes and checks they agree, bit
//! for bit: a vertical edge's 16 rows of 8 samples turned into 8 lanes of 16 for the
//! deblocking filter, and back; the 4x4 and 8x8 inverse transforms added to a prediction, for
//! coefficients of 16 bits, as scaled coefficients are; and the deblocking filter's luma and
//! chroma edges, with α and β of any byte and tC0 from -1 to 25, as table 8-17 gives them.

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
    let d8: [i32; 64] = std::array::from_fn(|_| {
        let pair = [bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)];
        i32::from(i16::from_le_bytes(pair))
    });
    let px8: [[u8; 8]; 8] =
        std::array::from_fn(|_| std::array::from_fn(|_| bytes.next().unwrap_or(0)));
    let [vector, scalar] = twins::idct8_add(&d8, &px8);
    assert_eq!(vector, scalar);
    let mut byte = || bytes.next().unwrap_or(0);
    let e = twins::Edge {
        alpha: [byte(), byte()],
        beta: [byte(), byte()],
        tc0: std::array::from_fn(|_| (byte() % 27) as i8 - 1),
        strong: byte() % 2 == 1,
    };
    // Samples near one level, as the lines a filter changes are, from a level and a spread.
    let (level, spread) = (byte(), byte() % 64);
    let mut sample = || level.saturating_add(byte() % (spread + 1)).saturating_sub(spread / 2);
    let luma: [[u8; 16]; 8] = std::array::from_fn(|_| std::array::from_fn(|_| sample()));
    let [vector, scalar] = twins::luma_edge(&luma, &e);
    assert_eq!(vector, scalar);
    let chroma: [[u8; 16]; 4] = std::array::from_fn(|_| std::array::from_fn(|_| sample()));
    let [vector, scalar] = twins::chroma_edge(&chroma, &e);
    assert_eq!(vector, scalar);
});
