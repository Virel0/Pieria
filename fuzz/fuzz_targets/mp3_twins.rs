//! Runs pieria-mp3's fast parts beside their plain twins on any bytes and checks they agree:
//! Huffman decoding through the lookup tables, with sign bits folded in, against matching each
//! measured codeword in turn (the same values and bits taken, exactly), for the table the first
//! byte picks; and the long-block transform and the filter bank's DCT-II, on values the bytes
//! give, against their definitions in `f64`.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_mp3::twins;

/// A finite `f32` from four bytes, kept within a range real lines reach.
fn value(bytes: &[u8]) -> f32 {
    let mut word = [0u8; 4];
    for (w, b) in word.iter_mut().zip(bytes) {
        *w = *b;
    }
    let v = f32::from_le_bytes(word);
    if v.is_finite() { v.clamp(-1e9, 1e9) } else { 0.0 }
}

fuzz_target!(|data: &[u8]| {
    let [pick, rest @ ..] = data else {
        return;
    };
    let quads = pick & 0x80 != 0;
    let table = usize::from(pick & 31);
    if let Some([fast, slow]) = twins::huffman(table, quads, rest, 600) {
        assert_eq!(fast, slow, "table {table}, quads {quads}");
    }
    let values: Vec<f32> = rest.chunks(4).map(value).collect();
    let mut lines = [0.0f32; 18];
    for (l, v) in lines.iter_mut().zip(&values) {
        *l = *v;
    }
    let (fast, direct) = twins::long_transform(&lines);
    let size: f64 = lines.iter().map(|v| f64::from(v.abs())).sum();
    for (lane, scale) in fast.iter().zip([1.0, -0.5, 2.0, 0.0]) {
        for (got, want) in lane.iter().zip(&direct) {
            // Single precision through a few dozen operations, relative to the input's size.
            let err = (f64::from(*got) - want * scale).abs();
            assert!(err <= 1e-5 * size * 2.0 + 1e-30, "{got} {want} {scale}");
        }
    }
    let mut slot = [0.0f32; 32];
    for (s, v) in slot.iter_mut().zip(values.iter().skip(18)) {
        *s = *v;
    }
    let (fast, direct) = twins::dct32(&slot);
    let size: f64 = slot.iter().map(|v| f64::from(v.abs())).sum();
    for (got, want) in fast.iter().zip(&direct) {
        assert!((f64::from(*got) - want).abs() <= 1e-5 * size + 1e-30, "{got} {want}");
    }
});
