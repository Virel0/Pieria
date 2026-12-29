//! Runs the quick loops of `pieria-vp9` beside the specification's wording of them on any
//! bytes and checks they agree: the loop filter that takes eight lines of an edge at once,
//! in vector registers and in arrays, against the one that takes a line, at every filter size, strength and bit depth; and the
//! inverse transforms written as straight-line code, in registers of four numbers of 32
//! bits, in arrays of four and in 64 bits, against the
//! butterflies of the specification, for every size and type, with coefficients as large as
//! a conformant stream's; and the interpolation filters over a block of samples of 8, 10 and 12
//! bits, across and down, with every filter's taps; and the loop filter for samples of 8 bits, which
//! takes two edges of eight places at once where they lie in the plane; and the rows of a
//! picture written out.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_vp9::twins;

fuzz_target!(|data: &[u8]| {
    let Some((&[kind, a, b, c], rest)) = data.split_first_chunk::<4>() else {
        return;
    };
    if kind >= 224 {
        // Two planes of a few rows, written from any place within a cache line on.
        let (stride, rows) = (1 + usize::from(a % 200), usize::from(b % 4));
        let width = usize::from(c) % (stride + 1);
        let mut bytes = rest.iter().copied().chain(std::iter::repeat(b));
        let mut plane = || bytes.by_ref().take(stride * rows).collect::<Vec<u8>>();
        let (u, v) = (plane(), plane());
        for up in [None, Some(u32::from(kind % 9))] {
            let shape = [stride, width, rows, usize::from(kind & 31) + usize::from(b >> 2)];
            let [vector, plain] = twins::written(&u, &v, shape, up);
            assert_eq!(vector, plain);
        }
        return;
    }
    if kind % 4 == 3 {
        let mut samples = [c; twins::SQUARE * twins::SQUARE];
        samples.iter_mut().zip(rest).for_each(|(to, &s)| *to = s);
        // Samples near one another, so that the wide filters run too.
        if a & 32 != 0 {
            samples.iter_mut().for_each(|s| *s = 100 + (*s & 3));
        }
        let limits = [b, b.rotate_left(3) ^ c].map(|k| {
            let (lvl, limit) = (k & 63, 1 + (k >> 3) % 63);
            [limit, 2 * (lvl + 2) + limit, lvl >> 4]
        });
        let reaches = [a & 3, (a >> 2) & 3];
        let [vector, plain, worded] = twins::edges(&samples, a & 16 != 0, reaches, limits);
        assert_eq!(vector, plain);
        assert_eq!(plain, worded);
        return;
    }
    if kind % 4 == 2 {
        // A block of up to 16 by 16 filtered across or down, from rows 24 apart or, as
        // between the two filters of a block, from rows that end where the block does.
        let size = [1 + usize::from(a & 15), 1 + usize::from(a >> 4)];
        let tight = b & 128 != 0;
        let stride = if tight { size[0] } else { 24 };
        let mut src: Vec<u8> = rest.to_vec();
        let step = if b & 1 == 0 { 1 } else { stride };
        let (rows, past) = if step == 1 { (size[1], 7) } else { (size[1] + 7, 0) };
        src.resize(if tight { stride * rows + past } else { stride * 24 }, c);
        let taps = [usize::from(b >> 1) & 3, usize::from(b >> 3) & 15];
        if kind & 4 != 0 {
            // The same with samples of 10 or 12 bits.
            let bits = if kind & 8 == 0 { 10 } else { 12 };
            let up = |&s: &u8| (u16::from(s) << (bits - 8)) | u16::from(s & 3);
            let src: Vec<u16> = src.iter().map(up).collect();
            let max = (1 << bits) - 1;
            let [vector, plain, worded] =
                twins::eight_tap_wide((&src, stride), step, taps, size, max);
            assert_eq!(vector, plain);
            assert_eq!(plain, worded);
            return;
        }
        let [vector, plain, worded] = twins::eight_tap((&src, stride), step, taps, size);
        assert_eq!(vector, plain);
        assert_eq!(plain, worded);
        return;
    }
    if kind % 4 == 0 {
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
    let mut dst = vec![c; n0 * n0];
    dst.iter_mut().zip(rest.iter().rev()).for_each(|(to, &s)| *to = s);
    let shape = (n, tx_type, lossless, rows);
    let [added, plainly, as_worded] = twins::transform_add(&block, shape, &dst);
    assert_eq!(added, plainly);
    if energy < 30_000 {
        assert_eq!(plainly, as_worded);
    }
    let [vector, plain, wide, worded] = twins::transform(&block, n, tx_type, lossless, rows);
    assert_eq!(vector, plain);
    assert_eq!(wide, worded);
    if energy < 30_000 {
        assert_eq!(plain, worded);
    }
});
