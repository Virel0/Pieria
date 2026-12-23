//! Runs pieria-hevc's vector code and its twins in plain Rust on any numbers and checks they
//! agree, bit for bit: the interpolation filters across and down from samples of 8 and of 10
//! bits, and down from what a filter across left, with every filter of luma and chroma, at
//! every even size up to 64, from samples that end with the last the filter reads; and a stage
//! of the inverse transforms at every size, with any lines and columns used.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_hevc::twins::{self, From};

fuzz_target!(|data: &[u8]| {
    let Some((head, body)) = data.split_first_chunk::<8>() else {
        return;
    };
    if body.is_empty() {
        return;
    }
    let head = head.map(usize::from);
    let mut bytes = body.iter().copied().cycle();
    let mut number = || i16::from_le_bytes([bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)]);

    let (w, h) = (2 * (1 + head[0] % 32), 1 + head[1] % 64);
    let (at, stride) = (head[2] % 8, w + 7 + head[3] % 8);
    let fraction = 1 + head[4] % 10;
    // Luma's filters have eight taps, chroma's four.
    let taps = if fraction < 4 { 8 } else { 4 };
    let across = at + stride * (h - 1) + w + taps - 1;
    let down = at + stride * (h + taps - 2) + w;
    let numbers: Vec<i16> = (0..across.max(down)).map(|_| number()).collect();
    let samples: Vec<u16> = numbers.iter().map(|&v| v as u16 & 1023).collect();
    let small: Vec<u8> = numbers.iter().map(|&v| v as u8).collect();
    for from in [
        From::AcrossBytes(&small[..across]),
        From::DownBytes(&small[..down]),
        From::Across(&samples[..across]),
        From::Down(&samples[..down]),
        From::Again(&numbers[..down]),
    ] {
        let [vector, twin] = [true, false].map(|vector| {
            let mut out = vec![0; w * h];
            twins::filter(vector, from, [at, stride], [w, h], fraction, &mut out);
            out
        });
        assert!(vector == twin, "{w}x{h}, filter {fraction}");
    }

    let n = 4 << (head[5] % 4);
    let sine = n == 4 && head[5] >= 128;
    let (used, columns) = (1 + head[6] % n, 1 + head[7] % n);
    let mut input: Vec<i16> = (0..n * n).map(|_| number()).collect();
    input[used * n..].fill(0);
    let shift = [7, 10, 12][head[4] % 3];
    let [vector, twin] = [true, false].map(|vector| {
        let mut out = vec![0; n * n];
        twins::stage(vector, sine, &input, n, [used, columns], shift, &mut out);
        out.truncate(columns * n);
        out
    });
    assert!(vector == twin, "stage {n}, {used} lines, {columns} columns");
});
