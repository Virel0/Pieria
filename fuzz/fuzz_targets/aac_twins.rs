//! Runs pieria-aac's code for wider instructions and its twin on any bytes and checks they
//! agree, bit for bit: SBR's decode of frames cut from the data as the `sbr` target cuts them,
//! for the element the first byte picks (one channel, a pair, or one channel given as two with
//! parametric stereo) over cores of floats the bytes give; the loops SBR keeps out of line, the
//! filter banks' modulation of a slot and parametric stereo's mixing of one, on 32-bit floats
//! the bytes give. Where the processor lacks the instructions, only the twin runs. A NaN equals any NaN: which NaN an operation on two of them gives depends on the
//! order of its operands, which the compiler may swap.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::sbr::MAX_FILL;
use pieria_aac::sbr::qmf::Complex;
use pieria_aac::twins::{self, Kind};

/// Whether `a` and `b` are the same bits, any NaN equal to any NaN.
fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan())
}

fn flat(c: &[Complex]) -> Vec<f32> {
    c.iter().flat_map(|x| [x.re, x.im]).collect()
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else {
        return;
    };
    let values: Vec<f32> = rest
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| f32::from_le_bytes(w))
        .collect();
    // Frames: two length bytes each, then that much SBR data, up to what a fill element holds;
    // zero for a frame without. Each frame's core repeats the floats from its data on.
    let rate = usize::from(pick & 0x0f) % 12;
    let kind = match pick >> 4 & 3 {
        0 => Kind::Single,
        1 => Kind::Pair,
        _ => Kind::Stereo,
    };
    let mut cut = rest;
    let mut cores = Vec::new();
    let mut fills = Vec::new();
    while let Some((&[low, high], more)) = cut.split_first_chunk::<2>()
        && fills.len() < 16
    {
        let len = usize::from(u16::from_le_bytes([low, high])) % (MAX_FILL + 1);
        let (fill, more) = more.split_at(len.min(more.len()));
        let from = (rest.len() - more.len()) / 4;
        let core: Vec<f32> = values
            .iter()
            .cycle()
            .skip(from)
            .take(2048)
            .copied()
            .collect();
        cores.push(if values.is_empty() {
            vec![0.0; 2048]
        } else {
            core
        });
        fills.push((len > 0).then_some(fill));
        cut = more;
    }
    let frames: Vec<(Option<&[u8]>, &[f32])> = fills
        .iter()
        .zip(&cores)
        .map(|(f, c)| (*f, c.as_slice()))
        .collect();
    if let (Some(wide), twin) = twins::sbr_frames(rate, kind, &frames) {
        assert!(same(&wide, &twin));
    }
    if let (Some(wide), twin) = twins::fold(&values) {
        assert!(same(&wide, &twin));
    }
    if let (Some(wide), twin) = twins::analysis(&values) {
        assert!(same(&flat(&wide), &flat(&twin)));
    }
    if let (Some(wide), twin) = twins::synthesis(&values) {
        assert!(same(&wide, &twin));
    }
    if let (Some(wide), twin) = twins::ps_mix(&values) {
        assert!(same(&flat(&wide), &flat(&twin)));
    }
    let n = usize::from(pick % 64);
    if let (Some(wide), twin) = twins::whiten(values.get(..10 * n).unwrap_or(&values)) {
        assert!(same(&flat(&wide), &flat(&twin)));
    }
    if let (Some(wide), twin) = twins::adjust_run(values.get(..9 * n).unwrap_or(&values)) {
        assert!(same(&flat(&wide), &flat(&twin)));
    }
    let doubles: Vec<f64> = rest
        .as_chunks::<8>()
        .0
        .iter()
        .map(|&w| f64::from_le_bytes(w))
        .collect();
    if let (Some(wide), twin) = twins::sums(&doubles) {
        let (wide, twin) = (
            wide.as_flattened().as_flattened(),
            twin.as_flattened().as_flattened(),
        );
        assert!(
            wide.iter()
                .zip(twin)
                .all(|(a, b)| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan())
        );
    }
});
