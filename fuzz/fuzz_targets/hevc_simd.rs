//! Runs pieria-hevc's vector code and its twins in plain Rust on any numbers and checks they
//! agree, bit for bit: the interpolation filters across and down from samples of 8 and of 10
//! bits, and down from what a filter across left, with every filter of luma and chroma, at
//! every even size up to 64, from samples that end with the last the filter reads; a stage of
//! the inverse transforms at every size, with any lines and columns used; and on samples of
//! either kind the deblocking of an edge, the angular predictions, weighted predictions and
//! plain ones, residuals, sample offsets, and the writing of finished samples from any place on.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_hevc::twins::{self, From, Step};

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

    steps(&head, &mut number);
    finished(&head, &mut number);
});

/// The steps that leave samples, on bytes and on samples of 10 bits.
fn steps(head: &[usize; 8], number: &mut impl FnMut() -> i16) {
    for bytes in [true, false] {
        let mask = if bytes { 255 } else { 1023 };
        let mut some = |n: usize| -> Vec<u16> { (0..n).map(|_| number() as u16 & mask).collect() };
        // Smooth samples, as only those are filtered: the numbers' last few bits on a level, up
        // to the most there is.
        let level = some(1)[0];
        let (stride, rough) = (8 + head[3] % 9, 1 + head[4] as u16 % 64);
        let plane: Vec<u16> = some(stride * 8)
            .iter()
            .map(|v| (level + v % rough).min(mask))
            .collect();
        let field: Vec<u16> = some(256)
            .iter()
            .map(|v| (level + v % rough).min(mask))
            .collect();
        let line = 1 + head[0] % 100;
        let lines = [some(line), some(line), some(line)];
        let mut refs = [0; 97];
        refs.copy_from_slice(&some(97));
        let side = 4 << (head[5] % 4);
        let w = [2, 4, 6, 8, 12, 16, 24, 32, 48, 64][head[0] % 10];
        let h = 1 + head[1] % 8;

        // A sixth past what predictions reach either way, less than 16 bits hold.
        let from = [0; 2].map(|_| -> Vec<i16> { (0..w * h).map(|_| number()).collect() });
        // Any numbers or small ones, on samples of any level.
        let few = if head[6] >> 7 & 1 == 1 { i16::MAX } else { 511 };
        let residual: Vec<i16> = (0..side * side).map(|_| number() % few).collect();
        let block: Vec<u16> = (0..side * side).map(|_| number() as u16 & mask).collect();
        let mut small =
            |least: i32, most: i32| least + i32::from(number() as u16) % (most - least + 1);
        let most = if bytes { 7 } else { 31 };
        let offsets = [0; 4].map(|_| small(-most, most) as i16);
        let weights = [0; 2].map(|_| (small(-128, 255), small(-512, 508)));
        let (beta, tc) = ([0; 2].map(|_| small(0, 256)), [0; 2].map(|_| small(0, 96)));
        let (beta, tc) = (beta.map(|v| v as i16), tc.map(|v| v as i16));
        let bit = |n: usize| head[6] >> n & 1 == 1;
        let down = bit(0);
        let at = [if down { 4 * stride } else { 4 }, stride];
        let keep = [[bit(1), bit(2)], [bit(3), bit(4)]];
        let (lines, room) = (lines.each_ref().map(Vec::as_slice), vec![1; line]);
        for (step, data) in [
            (
                Step::LumaEdge {
                    at,
                    down,
                    beta,
                    tc,
                    keep,
                },
                &plane,
            ),
            (
                Step::ChromaEdge {
                    at,
                    down,
                    tc: tc[0],
                    keep: keep[0],
                },
                &plane,
            ),
            (
                Step::Angular {
                    refs: &refs,
                    angle: small(-32, 32),
                    swapped: bit(5),
                },
                &vec![0; side * side],
            ),
            (
                Step::Weighted {
                    from: from.each_ref().map(Vec::as_slice),
                    both: bit(6),
                    w,
                    log2: if bytes { 6 } else { 4 } + head[7] as u32 % 8,
                    weights,
                },
                &vec![0; w * h],
            ),
            (Step::Residual(&residual), &block),
            (
                Step::Plain {
                    from: from.each_ref().map(Vec::as_slice),
                    both: bit(6),
                    w,
                },
                &vec![0; w * h],
            ),
            (Step::EdgeOffset { lines, offsets }, &room),
            (
                Step::LineOffsets {
                    from: &field,
                    stride: if bit(6) { 64 } else { line },
                    class: usize::from(head[2] as u8 % 4),
                    band: bit(4).then_some(head[2] as u8 % 32),
                    offsets,
                    aligned: bit(5),
                },
                &field,
            ),
            (
                Step::BandOffset {
                    line: lines[0],
                    position: head[2] as u8 % 32,
                    offsets,
                },
                &room,
            ),
            (Step::Copy(lines[0]), &room),
        ] {
            let [vector, twin] = [true, false].map(|v| twins::step(v, bytes, step, data));
            assert!(vector == twin, "bytes {bytes}, {step:?}");
        }
    }
}

/// The writing of finished samples, from a register's place or any other.
fn finished(head: &[usize; 8], number: &mut impl FnMut() -> i16) {
    let (n, skip) = (head[0] % 100, head[2] % 17);
    let [u, v] = [0; 2].map(|_| -> Vec<u16> { (0..n).map(|_| number() as u16 & 1023).collect() });
    for (bytes, v, each) in [
        (true, Some(&v[..]), 2),
        (false, Some(&v[..]), 4),
        (false, None, 2),
    ] {
        // Room after the last that has to stay as it is.
        let [vector, twin] = [true, false].map(|vector| {
            let mut out = vec![7; skip + n * each + 3];
            twins::finish(vector, bytes, &u, v, 6, &mut out[skip..]);
            out
        });
        assert!(vector == twin, "{n} finished, bytes {bytes}, from {skip}");
    }
}
