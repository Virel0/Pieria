//! The decoder against `pieria-av1enc`'s preset `LIVE`: its frames decode to the encoder's
//! reconstruction, sample for sample, at both bit depths, with a bit rate to meet, and the
//! bytes are the same on any number of threads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_av1dec::{Decoder, Frame};
use pieria_av1enc::{Encoded, Gop, Picture, Preset, Rate, Settings, Tiling, Tools};
use pieria_core::{Limits, Threads};

/// A picture of `w` by `h` samples of `depth` bits that moves from frame to frame: patterns
/// drifting each its own way over a ramp, with a little noise that changes.
fn plane(w: usize, h: usize, depth: u8, frame: usize, seed: u32) -> Vec<u16> {
    let max = (1u32 << depth) - 1;
    let mut state = (seed + 31 * frame as u32).wrapping_mul(2_654_435_761) | 1;
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (state >> 29) * max / 255;
            let a = ((x * 2 + 3 * frame) / 14 + y / 9) % 2;
            let b = ((x + 4 * w - 2 * frame) / 23 + (y + frame / 2) / 17) % 3;
            let ramp = ((x + y + seed as usize) as u32 * max / 400) % (max / 2 + 1);
            (ramp / 2 + a as u32 * max / 5 + b as u32 * max / 9 + noise).min(max) as u16
        })
        .collect()
}

/// The frames a decoder shows of `units`, as planes of 16-bit samples.
fn decode(units: &[Encoded]) -> Vec<[Vec<u16>; 3]> {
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
    for unit in units {
        decoder.push(&unit.data, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    assert_eq!((decoder.units_dropped(), decoder.frames_skipped()), (0, 0));
    frames
}

/// `frames` pictures of `size` at `depth` bits coded with `LIVE` on `threads`, a key frame
/// every 9, checked against the decoder.
fn check(
    size: (usize, usize),
    depth: u8,
    (quantizer, rate): (u8, Rate),
    threads: usize,
    frames: usize,
) -> Vec<Encoded> {
    let (w, h) = size;
    let settings = Settings {
        width: w as u32,
        height: h as u32,
        bit_depth: depth,
        quantizer,
    };
    let tiling = Tiling {
        carry_cdfs: true,
        ..Tiling::default()
    };
    let mut gop = Gop::tiled(settings, 9, &tiling, &Limits::default())
        .unwrap()
        .with_preset(Preset::LIVE)
        .with_tools(Tools {
            restoration: false,
            ..Tools::ALL
        })
        .with_threads(Threads::new(threads))
        .with_rate(rate)
        .unwrap()
        .with_reconstruction();
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut units = Vec::new();
    for frame in 0..frames {
        let y = plane(w, h, depth, frame, 1);
        let u = plane(cw, ch, depth, frame / 2, 2);
        let v = plane(cw, ch, depth, frame / 2, 3);
        let picture = Picture {
            y: &y,
            u: &u,
            v: &v,
        };
        units.push(gop.encode(&picture).unwrap());
    }
    let shown = decode(&units);
    assert_eq!(shown.len(), frames);
    for (n, (frame, unit)) in shown.iter().zip(&units).enumerate() {
        for (p, (got, want)) in frame.iter().zip(&unit.reconstruction).enumerate() {
            let at = got.iter().zip(want).position(|(a, b)| a != b);
            assert!(
                at.is_none(),
                "{size:?} at {depth} bits: frame {n} plane {p} at {at:?}"
            );
        }
    }
    units
}

const QUALITY: Rate = Rate::ConstantQuality;

#[test]
fn live_frames_decode_to_the_encoders_reconstruction() {
    for (size, depth) in [((200, 136), 8), ((130, 70), 10), ((264, 200), 8)] {
        for quantizer in [40, 110, 190] {
            check(size, depth, (quantizer, QUALITY), 1, 20);
        }
    }
}

#[test]
fn live_codes_the_same_bytes_on_any_number_of_threads() {
    for (size, depth) in [((264, 200), 8), ((200, 136), 10)] {
        let one = check(size, depth, (120, QUALITY), 1, 20);
        for threads in [2, 5] {
            let several = check(size, depth, (120, QUALITY), threads, 20);
            assert!(one == several, "{size:?} on {threads} threads");
        }
    }
}

#[test]
fn live_sized_to_a_bit_rate_decodes_and_comes_near_it() {
    let rate = Rate::TargetBitrate {
        bits_per_second: 300_000,
        frame_rate: (24, 1),
    };
    let units = check((264, 200), 8, (120, rate), 2, 72);
    let bits: usize = units.iter().map(|unit| unit.data.len() * 8).sum();
    // Three seconds at 300 kbit/s.
    assert!((600_000..1_200_000).contains(&bits), "{bits} bits");
}
