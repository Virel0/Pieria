//! Runs pieria-hevcenc's vector code and its twins in plain Rust on any bytes and checks they
//! agree, bit for bit: the Hadamard sum of 8x8 differences of samples, the sum of absolute
//! differences of two lines of any length, the forward transform along the lines of blocks of 4
//! to 32 at any rounding, a residual's levels at any quantiser, the way back from any levels,
//! what predictions leave of blocks, the sample adaptive offset of lines, turning blocks,
//! squared differences, what the look ahead asks of blocks, levels in a scan's order, and
//! interpolation of blocks of any width up to 66 with each filter of the specification, across,
//! down, and down again of any numbers.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_hevcenc::kernels::{self, Set};

/// The filters of tables 8-11 and 8-12, chroma's in the middle of eight taps.
const TAPS: [[i32; 8]; 10] = [
    [-1, 4, -10, 58, 17, -5, 1, 0],
    [-1, 4, -11, 40, 40, -11, 4, -1],
    [0, 1, -5, 17, 58, -10, 4, -1],
    [0, 0, -2, 58, 10, -2, 0, 0],
    [0, 0, -4, 54, 16, -2, 0, 0],
    [0, 0, -6, 46, 28, -4, 0, 0],
    [0, 0, -4, 36, 36, -4, 0, 0],
    [0, 0, -4, 28, 46, -6, 0, 0],
    [0, 0, -2, 16, 54, -4, 0, 0],
    [0, 0, -2, 10, 58, -2, 0, 0],
];

/// What `of` gives, which must be the same with every instruction set.
fn same<T: PartialEq + std::fmt::Debug>(of: impl Fn(Set) -> T) {
    let all: Vec<T> = kernels::sets().into_iter().map(of).collect();
    assert!(all.windows(2).all(|w| w[0] == w[1]), "{all:?}");
}

/// A block's levels at a quantiser, from a residual within a spread, and the way back from any
/// numbers.
fn transforms(what: u8, how: u8, mut sample: impl FnMut() -> u8) {
    let n = 4usize << (how & 3);
    let depth = if how & 4 == 0 { 8 } else { 10 };
    let mut number = || i16::from_le_bytes([sample(), sample()]);
    let mut scratch = vec![0; n * n];
    if what % 9 == 4 {
        let qp = u32::from(how >> 3) * 2 + u32::from(what / 9 % 2);
        let scale = [26214, 23302, 20560, 18396, 16384, 14564][qp as usize % 6];
        let bits = 14 + qp / 6 + 15 - depth - n.ilog2();
        let add = ([171u64, 341][usize::from(what / 18 % 2)] << bits) >> 10;
        // Up to the samples' largest difference, or closer to zero.
        let most = ((1i16 << depth) - 1) >> (what / 36);
        let residual: Vec<i16> = (0..n * n).map(|_| number() % (most + 1)).collect();
        let levels = |at: Set, scratch: &mut Vec<i16>| {
            let mut block = residual.clone();
            let step = [scale, add as u32, bits];
            kernels::levels(at, (n, depth), step, &mut block, scratch).then_some(block)
        };
        same(|at| levels(at, &mut vec![0; n * n]));
        // The coefficients that levels are chosen for, from six tenths of a step on.
        let least = (3u64 << bits).div_ceil(5 * u64::from(scale)) as u32;
        same(|at| {
            let (mut block, mut scratch) = (residual.clone(), vec![0; n * n]);
            kernels::coefficients(at, (n, depth), least, &mut block, &mut scratch).then_some(block)
        });
        // And what a transform of every line, quantised after it, leaves.
        let mut whole = residual.clone();
        kernels::forward_at(kernels::sets()[0], n, &mut whole, &mut scratch);
        if depth == 8 {
            let level = |c: &i16| (u32::from(c.unsigned_abs()) * scale + add as u32) >> bits;
            let whole: Vec<i32> = whole
                .iter()
                .map(|c| level(c).min(32767) as i32 * i32::from(c.signum()))
                .collect();
            let ours = levels(kernels::sets()[0], &mut scratch);
            let ours = ours.unwrap_or_else(|| vec![0; n * n]);
            assert!(ours.iter().map(|&l| i32::from(l)).eq(whole));
        }
        return;
    }
    let (wide, high) = (1 + usize::from(what / 9) % n, 1 + usize::from(how >> 3) % n);
    let block: Vec<i16> = (0..n * n)
        .map(|i| {
            if i % n < wide && i / n < high {
                number()
            } else {
                0
            }
        })
        .collect();
    let by = [40, 45, 51, 57, 64, 72][usize::from(what) % 6];
    let shift = u32::from(how >> 4);
    same(|at| {
        let [mut scaled, mut back] = [block.clone(), block.clone()];
        let shifts = (by, 6u32.saturating_sub(shift), shift.saturating_sub(6));
        kernels::scale(at, shifts, &mut scaled);
        kernels::inverse_at(at, (n, depth), &mut back, &mut vec![0; n * n]);
        [scaled, back]
    });
}

/// What the mean of two predictions leaves of a block, and sums of absolute differences.
fn blocks(what: u8, how: u8, mut sample: impl FnMut() -> u8) {
    let n = 8usize << (how & 3);
    let wide = n + usize::from(how >> 2 & 7);
    if what % 9 == 6 {
        let high = 1 + usize::from(what >> 3);
        let a: Vec<u8> = (0..n * high).map(|_| sample()).collect();
        let b: Vec<u8> = (0..wide * high).map(|_| sample()).collect();
        let most = (how >> 5 != 0).then(|| u64::from(sample()) << (how >> 5));
        let most = most.unwrap_or(u64::MAX);
        same(|at| kernels::sad_block(at, [&a, &b], [n, wide], [n, high], most));
        // The same samples as ones of 10 bits, each with two bits more.
        let [a, b] = [a, b].map(|v| {
            let deep = v.iter().map(|&v| u16::from(v) << 2 | u16::from(v >> 6));
            deep.collect::<Vec<u16>>()
        });
        same(|at| kernels::sad_deep(at, [&a, &b], [n, wide], [n, high], most));
        return;
    }
    let mut words = |count: usize| -> Vec<u16> {
        let word = |_| u16::from_le_bytes([sample(), sample()]) & 1023;
        (0..count).map(word).collect()
    };
    let (source, a, b) = (words(n * n), words(wide * n), words(wide * n));
    same(|at| kernels::left_deep(at, &source, [&a, &b], wide, n));
    let small = if how >> 5 == 0 { 4 } else { n };
    same(|at| kernels::squares_deep(at, &source, &a, small));
    let source: Vec<u8> = source.iter().map(|&v| v as u8).collect();
    let [a, b] = [a, b].map(|v| v.iter().map(|&v| v & 255).collect::<Vec<u16>>());
    same(|at| kernels::left(at, &source, [&a, &b], wide, n));
    same(|at| kernels::squares(at, &source, &a, small));
}

/// The sample adaptive offset of a line, and a block's lines for its columns.
fn lines(what: u8, how: u8, mut sample: impl FnMut() -> u8) {
    let count = 1 + usize::from(how) % 64;
    // Any samples, or ones that are often alike.
    let mask = if what & 64 == 0 { 255 } else { 3 };
    let by = [(); 4].map(|()| sample() as i8);
    let mut line = || (0..count).map(|_| sample() & mask).collect::<Vec<u8>>();
    let [source, here, a, b] = [line(), line(), line(), line()];
    same(|at| {
        let mut out = vec![0; count];
        kernels::offset(at, &here, [&a, &b], by, &mut out);
        (kernels::sorted(at, &source, &here, [&a, &b]), out)
    });
    let mut number = || i16::from_le_bytes([sample() & mask, sample() & mask]);
    let sub = [(); 4].map(|()| [(); 4].map(|()| number()));
    same(|at| kernels::gathered(at, sub.each_ref(), count % 3));
    let n = 4usize << (how >> 6);
    let block: Vec<u16> = (0..n * n)
        .map(|_| u16::from_le_bytes([sample(), sample()]))
        .collect();
    same(|at| {
        let mut block = block.clone();
        kernels::turn(at, n, &mut block);
        block
    });
}

fuzz_target!(|data: &[u8]| {
    let Some((&[what, how], body)) = data.split_first_chunk::<2>() else {
        return;
    };
    if body.is_empty() {
        return;
    }
    let mut bytes = body.iter().copied().cycle();
    let mut sample = || bytes.next().unwrap_or(0);
    match what % 9 {
        0 => {
            // Differences of samples of 8 bits, as the kernel is for.
            let block = [(); 8].map(|_| [(); 8].map(|_| i16::from(sample()) - i16::from(sample())));
            same(|at| kernels::hadamard(at, &block));
        }
        1 => {
            let a: Vec<u8> = (0..how).map(|_| sample()).collect();
            let b: Vec<u8> = (0..how.rotate_left(3)).map(|_| sample()).collect();
            same(|at| kernels::apart(at, &a, &b));
            // And what the look ahead asks of blocks, in lines of 10 bytes and more.
            let strides = [how & 15, how >> 4].map(|more| 10 + usize::from(more));
            let [a, b] = strides.map(|s| (0..9 * s + 10).map(|_| sample()).collect::<Vec<u8>>());
            same(|at| kernels::looked(at, [&a, &b], strides));
        }
        2 => {
            let (width, height) = (1 + usize::from(how) % 66, 1 + usize::from(what >> 2) % 18);
            let filter = sample();
            let taps = match TAPS.get(usize::from(filter % 10)) {
                Some(taps) => *taps,
                None => return,
            };
            // Lines that end with the last sample a filter reads, or up to 15 later.
            let long = width + 7 + usize::from(filter >> 4);
            let samples: Vec<u8> = (0..long * (height + 7)).map(|_| sample()).collect();
            let lines: Vec<&[u8]> = samples.chunks_exact(long).collect();
            let narrow: Vec<&[u8]> = lines.iter().filter_map(|l| l.get(7..)).collect();
            let two = |s: &mut dyn FnMut() -> u8| i16::from_le_bytes([s(), s()]);
            let words: Vec<i16> = (0..width * (height + 7))
                .map(|_| two(&mut sample))
                .collect();
            let deep: Vec<u16> = samples.iter().map(|&v| u16::from(v) * 4 + 3).collect();
            let deep: Vec<&[u16]> = deep.chunks_exact(long).collect();
            let narrow_deep: Vec<&[u16]> = deep.iter().filter_map(|l| l.get(7..)).collect();
            same(|at| {
                let mut out = [(); 2].map(|()| vec![0; width * height]);
                let [across, down] = &mut out;
                kernels::across_deep(at, &deep, &taps, width, across);
                kernels::down_deep(at, &narrow_deep, &taps, width, down);
                out
            });
            same(|at| {
                let mut out = [(); 3].map(|()| vec![0; width * height]);
                let [across, down, again] = &mut out;
                kernels::across_block(at, &lines, &taps, width, across);
                kernels::down_block(at, &narrow, &taps, width, down);
                kernels::down_again(at, &words, &taps, width, again);
                out
            });
        }
        4 | 5 => transforms(what, how, sample),
        6 | 7 => blocks(what, how, sample),
        8 => lines(what, how, sample),
        _ => {
            let n = 4usize << (how & 3);
            let shift = 1 + u32::from(how >> 2 & 15);
            let number = |s: &mut dyn FnMut() -> u8| i16::from_le_bytes([s(), s()]);
            let from: Vec<i16> = (0..n * n).map(|_| number(&mut sample)).collect();
            same(|at| {
                let mut to = vec![0; n * n];
                kernels::along(at, n, shift, &from, &mut to);
                to
            });
        }
    }
});
