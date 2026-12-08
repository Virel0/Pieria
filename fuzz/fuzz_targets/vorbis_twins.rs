//! Runs pieria-vorbis's code compiled for wider instructions and its twin on any bytes and
//! checks they agree, bit for bit: packets cut from the data by a length byte each, decoded up
//! to their windowed block for a real stream's headers; and the inverse MDCT, at the size the
//! first byte picks, of 32-bit floats the rest gives. Where the processor lacks the
//! instructions, only the twin runs. A NaN equals any NaN: which NaN an operation on two of them
//! gives depends on the order of its operands, which the compiler may swap.

#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_vorbis::{Decoder, twins};

/// A real stream's decoder: libvorbis's headers for 44.1 kHz stereo at quality 5.
fn real() -> &'static Decoder {
    static REAL: OnceLock<Decoder> = OnceLock::new();
    REAL.get_or_init(|| {
        let file: &[u8] = include_bytes!("../../crates/pieria-vorbis/tests/files/stereo-q5.mka");
        let limits = Limits::default();
        let mkv = pieria_mkv::read(file, &limits).unwrap();
        Decoder::from_codec_private(&mkv.tracks[0].codec_private, &limits).unwrap()
    })
}

/// Whether `a` and `b` are the same bits, any NaN equal to any NaN.
fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan())
}

fuzz_target!(|data: &[u8]| {
    let mut rest = data;
    let mut cut = 0;
    while let Some((&len, more)) = rest.split_first().filter(|_| cut < 16) {
        let (packet, more) = more.split_at(usize::from(len).min(more.len()));
        if let (Some(wide), twin) = twins::windowed(real(), packet) {
            match (wide, twin) {
                (Ok(w), Ok(t)) => assert!(same(&w, &t)),
                (w, t) => assert_eq!(w.err(), t.err()),
            }
        }
        rest = more;
        cut += 1;
    }
    let Some((&size, words)) = data.split_first() else {
        return;
    };
    let values: Vec<f32> = words
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| f32::from_le_bytes(w))
        .collect();
    if let (Some(wide), twin) = twins::imdct(u32::from(size), &values) {
        assert!(same(&wide, &twin));
    }
});
