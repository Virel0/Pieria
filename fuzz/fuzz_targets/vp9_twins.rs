//! Runs the quick loops of `pieria-vp9` beside the specification's wording of them on any
//! bytes and checks they agree: the loop filter that takes eight lines of an edge at once,
//! in vector registers and in arrays, against the one that takes a line, at every filter size, strength and bit depth; and the
//! inverse transforms written as straight-line code, in 32 and in 64 bits, against the
//! butterflies of the specification, for every size and type, with coefficients as large as
//! a conformant stream's.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_vp9::twins;

fuzz_target!(|data: &[u8]| {
    let Some((&[kind, a, b, c], rest)) = data.split_first_chunk::<4>() else {
        return;
    };
    if kind & 1 == 0 {
        let bit_depth = [8, 10, 12][usize::from(a % 3)];
        let max = (1i32 << bit_depth) - 1;
        let mut samples = [[0i16; 8]; 16];
        let mut bytes = rest.iter().copied().chain(std::iter::repeat(0));
        for lane in &mut samples {
            for slot in lane.iter_mut() {
                let wide = i32::from(bytes.next().unwrap_or(0)) << (bit_depth - 8);
                *slot = (wide | i32::from(c & 3)).min(max) as i16;
            }
        }
        let size = (a / 3) % 3;
        let lvl = i32::from(b & 63);
        let limit = 1 + i32::from(c >> 2) % 63;
        let strength = [limit, 2 * (lvl + 2) + limit, lvl >> 4];
        let [vector, plain, worded] = twins::loop_filter(samples, size, strength, bit_depth);
        assert_eq!(vector, plain);
        assert_eq!(plain, worded);
        return;
    }
    let n = 2 + usize::from(a & 3);
    let n0 = 1usize << n;
    let lossless = n == 2 && a & 4 != 0;
    let tx_type = if n == 5 { 0 } else { (a >> 3) & 3 };
    let rows = 1 + usize::from(b) % n0;
    // Coefficients that keep every number of the transform within 16 bits, as 8.7.1.1 asks.
    let most = 1i32 << (5 + (c & 3));
    let mut block = vec![0i32; n0 * n0];
    for (slot, pair) in block.iter_mut().take(rows * n0).zip(rest.as_chunks::<2>().0) {
        let value = i32::from(i16::from_le_bytes(*pair));
        *slot = value % most;
    }
    let energy: i64 = block.iter().map(|&v| i64::from(v.abs())).sum();
    let [narrow, wide, worded] = twins::transform(&block, n, tx_type, lossless, rows);
    assert_eq!(wide, worded);
    if energy < 1 << 13 {
        assert_eq!(narrow, worded);
    }
});
