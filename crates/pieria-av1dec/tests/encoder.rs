//! The decoder against `pieria-av1enc`: every frame the encoder codes decodes to the
//! reconstruction the encoder made of it, sample for sample. The two were written apart from
//! the same specification, so each checks the other.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_av1dec::{Decoder, Frame};
use pieria_av1enc::{Encoder, Picture, Settings};
use pieria_core::Limits;

/// A picture with edges, gradients and noise: a plane of `w` by `h` samples of `depth` bits.
fn plane(w: usize, h: usize, depth: u8, seed: u32) -> Vec<u16> {
    let max = (1u32 << depth) - 1;
    let mut state = seed.wrapping_mul(2_654_435_761) | 1;
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (state >> 28) * max / 255;
            let ramp = (x * 3 + y * 5 + seed * 17) * max / 255 % (max + 1);
            let bars = if (x / 12 + y / 20) % 2 == 0 {
                max / 4
            } else {
                0
            };
            ((ramp / 2 + bars + noise).min(max)) as u16
        })
        .collect()
}

/// The frames a decoder shows of `unit`, as planes of 16-bit samples.
fn decode(unit: &[u8]) -> Vec<[Vec<u16>; 3]> {
    let mut decoder = Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        let (w, h) = (f.size[0] as usize, f.size[1] as usize);
        let bytes = if f.bit_depth > 8 { 2 } else { 1 };
        let sample = |s: &[u8]| {
            if bytes == 1 {
                u16::from(s[0])
            } else {
                u16::from_le_bytes([s[0], s[1]]) >> (16 - f.bit_depth)
            }
        };
        let all: Vec<u16> = f.data.chunks_exact(bytes).map(sample).collect();
        let (luma, chroma) = all.split_at(w * h);
        let u = chroma.iter().step_by(2).copied().collect();
        let v = chroma.iter().skip(1).step_by(2).copied().collect();
        frames.push([luma.to_vec(), u, v]);
        Ok(())
    };
    decoder.push(unit, &mut sink).unwrap();
    decoder.finish(&mut sink).unwrap();
    assert_eq!(decoder.stats().damaged_tiles, 0);
    frames
}

fn check_key_frame(w: usize, h: usize, depth: u8, quantizer: u8) {
    let settings = Settings {
        width: w as u32,
        height: h as u32,
        bit_depth: depth,
        quantizer,
    };
    let encoder = Encoder::new(settings, &Limits::default())
        .unwrap()
        .with_reconstruction();
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let (y, u, v) = (
        plane(w, h, depth, 1),
        plane(cw, ch, depth, 2),
        plane(cw, ch, depth, 3),
    );
    let encoded = encoder
        .encode(&Picture {
            y: &y,
            u: &u,
            v: &v,
        })
        .unwrap();
    let frames = decode(&encoded.data);
    assert_eq!(frames.len(), 1);
    for (plane, (got, want)) in frames[0].iter().zip(&encoded.reconstruction).enumerate() {
        let first = got.iter().zip(want).position(|(a, b)| a != b);
        if let Some(at) = first {
            let end = (at + 12).min(got.len());
            panic!(
                "{w}x{h} at {depth} bits, q {quantizer}: plane {plane} differs at {at}: {:?} against {:?}",
                &got[at..end],
                &want[at..end]
            );
        }
    }
}

#[test]
fn key_frames_decode_to_the_encoders_reconstruction() {
    for (w, h) in [(64, 64), (96, 80), (130, 70), (16, 16), (200, 136)] {
        for depth in [8, 10] {
            for quantizer in [20, 120, 220] {
                check_key_frame(w, h, depth, quantizer);
            }
        }
    }
}
