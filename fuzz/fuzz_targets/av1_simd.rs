//! Runs pieria-av1enc's vector code with every instruction set the processor has and its
//! scalar twins on any bytes and checks they agree, bit for bit: the matrix products of the
//! forward transform, the eight-tap filters of inter prediction, and the sums of absolute and
//! squared differences, at the sizes and in the ranges the encoder uses. Likewise the inverse
//! transform on several rows or columns at once and on one at a time, which must agree on
//! whether the coefficients stay in range and, when they do, on the residual.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_av1enc::twins;

fuzz_target!(|data: &[u8]| {
    let Some((&[kind, size, extra], rest)) = data.split_first_chunk::<3>() else {
        return;
    };
    let mut bytes = rest.iter().copied().cycle();
    let mut next16 = || {
        let pair = [bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)];
        i16::from_le_bytes(pair)
    };
    match kind % 4 {
        0 => {
            // A transform's residuals (at most 17 bits) times its bases, then the bases times
            // the result: any finite values of those sizes.
            let n = [1, 2, 3, 4, 8, 16, 32][usize::from(size % 7)];
            let a: Vec<f64> = (0..n * n)
                .map(|_| f64::from(next16()) * f64::from(extra) / 7.0)
                .collect();
            let b: Vec<f64> = (0..n * n).map(|_| f64::from(next16()) / 3.0).collect();
            let (each, twin) = twins::matmul(&a, &b, n);
            for out in each {
                assert_eq!(out, twin);
            }
        }
        1 => {
            // A window of samples of at most 10 bits and any taps of 8 bits.
            let w = 1 + usize::from(size % 64);
            let h = 1 + usize::from(extra % 64);
            let taps: [i32; 8] = std::array::from_fn(|_| i32::from(next16() >> 8));
            let window: Vec<i32> = (0..(w + 7) * (h + 7))
                .map(|_| i32::from(next16()) & 1023)
                .collect();
            let max = if extra & 0x80 != 0 { 1023 } else { 255 };
            let (each, twin) = twins::filters(&window, (w, h), &taps, max);
            for out in each {
                assert_eq!(out, twin);
            }
        }
        3 => {
            // Coefficients of any 18 bits, or held to the clamp of 7.12.3 or to small values,
            // for every size, the four transform types and both bit depths.
            let tx = usize::from(size % 4);
            let bit_depth = if size & 4 == 0 { 8 } else { 10 };
            let kind = if tx == 3 { 0 } else { (size >> 3) % 4 };
            let n = (4usize << tx) * (4 << tx);
            let limit = 1i32 << (7 + bit_depth);
            let dequant: Vec<i32> = (0..n)
                .map(|_| {
                    let v = i32::from(next16()) * (1 + i32::from(extra & 3));
                    match extra >> 6 {
                        0 => v,
                        1 => v.clamp(-limit, limit - 1),
                        2 => v >> 6,
                        _ => v >> 11,
                    }
                })
                .collect();
            let ((ok, wide), (expected, single)) = twins::inverse(&dequant, tx, kind, bit_depth);
            assert_eq!(ok, expected);
            if ok {
                assert_eq!(wide, single);
            }
        }
        _ => {
            // Blocks of samples of 16 bits.
            let n = usize::from(size) * 17 + usize::from(extra);
            let a: Vec<i32> = (0..n).map(|_| i32::from(next16() as u16)).collect();
            let b: Vec<i32> = (0..n).map(|_| i32::from(next16() as u16)).collect();
            let (each, twin) = twins::differences(&a, &b);
            for out in each {
                assert_eq!(out, twin);
            }
        }
    }
});
