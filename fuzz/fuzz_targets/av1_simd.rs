//! Runs pieria-av1enc's vector code with every instruction set the processor has and its
//! scalar twins on any bytes and checks they agree, bit for bit: the matrix products of the
//! forward transform, the eight-tap filters of inter prediction, the motion search's sums of
//! absolute differences over blocks of samples and of bytes, the CDEF filter over a block, and the deblocking filter
//! across the eight lines of an edge, at the sizes and in the ranges the encoder uses.
//! Likewise the inverse transform on several rows or columns at once and on one at a time,
//! which must agree on whether the coefficients stay in range and, when they do, on the
//! residual; and a block's levels from its samples with the forward transform's steps
//! compiled for AVX2 and plainly.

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
    match kind % 7 {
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
            // Coefficients as fine as the forward transform's, some a hair's breadth from an
            // edge between two levels, back to levels.
            let step = 2.0 + f64::from(extra) * 28.0;
            let coefficients: Vec<f64> = dequant
                .iter()
                .map(|&d| match d & 3 {
                    0 => f64::from(d >> 2) / 64.0,
                    1 => (f64::from(d >> 6) - 0.42) * step,
                    2 => (f64::from(d >> 6) + 0.42) * step * (1.0 + f64::from(d & 63) * 1e-7),
                    _ => f64::from(d) * 1.37,
                })
                .collect();
            let most = (131_071.0 / step) as i32;
            let worth = f64::from(size) / 256.0 * step * step / 64.0;
            let (each, twin) = twins::levels_of(&coefficients, step, most, worth);
            for out in each {
                assert_eq!(out, twin);
            }
        }
        2 => {
            // Two planes of any 16 bits, a block of up to 64 × 64 in each, the means with a
            // sample up to a row and one away, and a bound to stop at, often within reach.
            let n = 1 + usize::from(size % 64);
            let stride = n + usize::from(extra % 5);
            let after = usize::from(extra >> 4) % (stride + 2);
            let len = stride * (n + 1) + 2 - usize::from(size >> 7) * 3;
            let a: Vec<u16> = (0..len).map(|_| next16() as u16).collect();
            let b: Vec<u16> = (0..len).map(|_| next16() as u16).collect();
            let stop = match extra & 3 {
                0 => u64::MAX,
                1 => 0,
                _ => (next16() as u16 as u64) * (n as u64) * (n as u64) / 4,
            };
            let (each, twin) = twins::rows(&a, &b, (stride, n, after), stop);
            for out in each {
                assert_eq!(out, twin);
            }
            // And the same blocks of the samples' low bytes, as the search of a picture of
            // 8 bits sums them.
            let low = |v: &[u16]| v.iter().map(|&s| s as u8).collect::<Vec<u8>>();
            let (each, twin) = twins::bytes(&low(&a), &low(&b), (stride, n, after), stop / 256);
            for out in each {
                assert_eq!(out, twin);
            }
            // Against two predictions and their mean in one pass, at the sizes that has.
            let n = [8, 16, 32, 64].into_iter().rfind(|&side| side <= n).unwrap_or(8);
            if let Some((each, twin)) = twins::three(&low(&a), &low(&b), (stride.max(n), n, after)) {
                for out in each {
                    assert_eq!(out, twin);
                }
            }
        }
        3 => {
            // A window of 12 rows of samples of at most 10 bits around a block of 4 × 4 or
            // 8 × 8, and up to 12 neighbours as a filter has them: weights that add up to at
            // most 24, strengths of 1 to 60, shifts up to 8, places up to 2 samples away.
            let n = if size & 1 == 0 { 8 } else { 4 };
            let stride = 12 + usize::from(size >> 4);
            let max = if size & 2 == 0 { 255 } else { 1023 };
            let count = usize::from(extra % 13);
            let taps: Vec<(usize, i16, i16, u32)> = (0..count)
                .map(|_| {
                    let v = next16() as u16;
                    let (dy, dx) = (usize::from(v % 5), usize::from((v >> 3) % 5));
                    let weight = [1, 2, 2, 2][usize::from((v >> 6) % 4)];
                    let strength = 1 + ((v >> 8) % 60) as i16;
                    let shift =
                        u32::from(v >> 14) + u32::from(extra >> 6) + u32::from((v >> 12) & 2);
                    (dy * stride + dx, weight, strength, shift)
                })
                .collect();
            let window: Vec<u16> = (0..12 * stride).map(|_| next16() as u16 & max).collect();
            if let Some((each, twin)) = twins::cdef(&window, (stride, 2 * stride + 2, n), &taps) {
                for out in each {
                    assert_eq!(out, twin);
                }
            }
            // Samples of 8 bits also as bytes, with strengths a byte's filter has and any:
            // the block of 8 × 8 as the 16-bit twin makes it.
            if n == 8 && max == 255 {
                let bytes: Vec<u8> = window.iter().map(|&s| s as u8).collect();
                let small: Vec<(usize, i16, i16, u32)> = taps
                    .iter()
                    .map(|&(at, weight, strength, shift)| match extra & 1 {
                        0 => (at, weight, 1 + strength % 15, shift),
                        _ => (at, weight + (strength & 2), strength * 3, shift),
                    })
                    .collect();
                if let Some((each, twin)) = twins::cdef_bytes(&bytes, stride, &small) {
                    for out in each {
                        assert_eq!(out, twin);
                    }
                    let block = (stride, 2 * stride + 2, 8);
                    if let Some((_, wide)) = twins::cdef(&window, block, &small) {
                        let wide: Vec<u8> = wide.as_flattened().iter().map(|&s| s as u8).collect();
                        assert_eq!(wide, twin);
                    }
                }
            }
            // The same block at a frame's edge: some samples around it stand for neighbours
            // outside the frame.
            let gone: Vec<usize> = (0..usize::from(extra % 40))
                .map(|_| usize::from(next16() as u16) % (12 * stride))
                .collect();
            let block = (stride, 2 * stride + 2, n);
            if let Some((each, twin)) = twins::cdef_edged(&window, block, &taps, &gone) {
                for out in each {
                    assert_eq!(out, twin);
                }
            }
        }
        4 => {
            // Eight lines of samples of 8 or 10 bits across an edge of either direction, at
            // every size, level and sharpness: any samples, or each line near a level of
            // its own either side of the edge, as the wide filters need.
            let vertical = size & 1 == 0;
            let chroma = size & 2 != 0;
            let filter_size = [4, 8, if chroma { 8 } else { 16 }][usize::from((size >> 2) % 3)];
            let depth = if size & 0x10 == 0 { 8 } else { 10 };
            let max = (1u16 << depth) - 1;
            let stride = 16 + usize::from(size >> 5);
            let flat = extra & 0x80 != 0;
            // Where the edge lies in the block: a register's worth of samples into a row,
            // or as many rows down as the filter reads.
            let edge = match (vertical, filter_size) {
                (true, 16) => 8,
                (true, _) => 4,
                (false, 4) => 2,
                (false, 8) => 4 - usize::from(chroma),
                (false, _) => 7,
            };
            let block: Vec<u16> = (0..16 * stride)
                .map(|i| {
                    let v = next16() as u16;
                    if !flat {
                        return v & max;
                    }
                    let (x, y) = (i % stride, i / stride);
                    let (line, across) = if vertical { (y, x) } else { (x, y) };
                    let level = 300 + 16 * (line as u16 % 8) + u16::from(across >= edge) * (v >> 12);
                    (level + (v & 3) * (v >> 8 & 1)).min(max)
                })
                .collect();
            let strength = (extra & 63, (extra >> 6) & 1 | (size >> 5));
            let kind = (vertical, filter_size, chroma);
            if let Some((each, twin)) = twins::deblock(&block, stride, kind, strength, depth) {
                for out in each {
                    assert_eq!(out, twin);
                }
            }
        }
        6 => {
            // A block's levels straight from its samples, with the forward transform's steps
            // compiled for the widest registers and plainly: samples of either depth, near
            // their prediction or anywhere.
            let tx = usize::from(size % 4);
            let n = 4usize << tx;
            let (depth, top) = if extra & 1 == 0 { (8, 255) } else { (10, 1023) };
            let near = i32::from(extra >> 4) + 1;
            let pred: Vec<u16> = (0..n * n).map(|_| next16() as u16 & top).collect();
            let source: Vec<u16> = pred
                .iter()
                .map(|&p| match extra & 2 {
                    0 => (i32::from(p) + i32::from(next16()) % near).clamp(0, i32::from(top)) as u16,
                    _ => next16() as u16 & top,
                })
                .collect();
            let qindex = (next16() as u8).max(1);
            let (wide, plain) = twins::quick_levels(&source, &pred, tx, (depth, qindex));
            assert_eq!(wide, plain);
            // Levels back to samples, likewise: a few rows of them, small or of any size.
            if tx > 0 {
                let held = [4, 8, 16, 32][usize::from(extra >> 6)].min(n);
                let turned: Vec<i32> = (0..n * held)
                    .map(|_| {
                        let v = i32::from(next16());
                        if v % 5 == 0 { v >> (extra & 12) } else { 0 }
                    })
                    .collect();
                let [wide, plain] =
                    twins::fused_inverse(&turned, (tx, held), &pred, (depth == 10, qindex));
                assert_eq!(wide, plain);
            }
        }
        _ => {
            // Rows of samples of 8 or 10 bits for blocks up to 64 × 64, more often of the
            // sizes with vector code; taps the vector code takes (six, even, of magnitudes
            // adding up to 256 at most) and ones it leaves to the twins.
            let side = |v: u8| match v % 8 {
                0 => 4,
                k @ 1..=4 => 8 * usize::from(k),
                5 => 64,
                _ => 1 + usize::from(v >> 3),
            };
            let (w, h) = (side(size), side(extra));
            let stride = w + 7 + usize::from(size >> 6);
            let max = if extra & 0x80 != 0 { 1023 } else { 255 };
            let taps: [[i16; 8]; 2] = std::array::from_fn(|_| {
                let mut left = 256;
                std::array::from_fn(|t| {
                    let v = next16();
                    if v & 15 == 0 {
                        return v >> 9;
                    }
                    let most = if t == 0 || t == 7 { 0 } else { left / 2 };
                    let tap = 2 * ((v >> 8) % (most + 1));
                    left -= tap.abs();
                    tap
                })
            });
            let samples: Vec<u16> = (0..stride * (h + 7))
                .map(|_| next16() as u16 & max)
                .collect();
            let (each, twin) = twins::taps(&samples, stride, (w, h), &taps, max);
            for out in each {
                assert_eq!(out, twin);
            }
            // Samples of 8 bits also as bytes, which give the passes' results in 16 bits.
            if max == 255 {
                let bytes: Vec<u8> = samples.iter().map(|&s| s as u8).collect();
                let (each, held) = twins::taps_bytes(&bytes, stride, (w, h), &taps);
                assert_eq!(Some(&held[..]), twin.get(..held.len()));
                for out in each {
                    assert_eq!(out, held);
                }
            }
        }
    }
});
