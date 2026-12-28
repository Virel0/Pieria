//! What the integration tests share: moving pictures made from a formula, encoding them, and
//! decoding the result with Pieria's decoder.

#![allow(dead_code, reason = "each test program uses its own part")]

use pieria_core::{Error, Limits, Threads};
use pieria_headers::nal::annex_b;
use pieria_hevc::Decoder;
use pieria_hevcenc::{Coded, Frame, Settings, encode};

/// A triangle wave of period `p` from 0 to `a`.
fn tri(t: i64, p: i64, a: i64) -> i64 {
    (2 * t.rem_euclid(p) - p).abs() * a / p
}

/// Sample (`x`, `y`) of plane `p` of frame `f`, 0 to 255.
fn sample(kind: &str, (f, p): (i64, i64), (x, y): (i64, i64)) -> i64 {
    if kind == "noise" {
        let n = 2_654_435_761 * x + 2_246_822_519 * y + 3_266_489_917 * p + 668_265_263 * f;
        let n = n & 0xFFFF_FFFF;
        return (n ^ n >> 15) & 255;
    }
    let s = if p == 0 { 1 } else { 2 };
    let (gx, gy) = (16 * s * x, 16 * s * y);
    let kind = match kind {
        "cuts" if f / 5 % 2 == 1 => return 255 - sample("parts", (f, p), (x, y)),
        _ => kind,
    };
    let (gx, gy) = match kind {
        "still" => (gx, gy),
        "parts" if (s * x / 24 + s * y / 24) % 2 == 1 => (gx - 52 * f, gy + 32 * f),
        "fast" => (gx + 400 * f, gy - 300 * f),
        _ => (gx + 38 * f, gy - 26 * f),
    };
    let waves = tri(gx, 640, 90) + tri(gy + gx.div_euclid(3), 448, 70);
    (20 + waves + tri(gx - 2 * gy + 448 * p, 1024, 60)).clamp(0, 255)
}

/// `frames` frames of `kind` as raw `nv12`, or as `p010le` for a `depth` of 10.
pub fn moving(kind: &str, [width, height]: [u32; 2], depth: u8, frames: i64) -> Vec<u8> {
    let (w, h) = (i64::from(width), i64::from(height));
    let mut out = Vec::new();
    let mut put = |v: i64| {
        if depth == 8 {
            out.push(v as u8);
        } else {
            // Ten bits in the high bits, the lowest two not all zero.
            let v = (v as u16) << 2 | (v as u16 & 3);
            out.extend_from_slice(&(v << 6).to_le_bytes());
        }
    };
    for f in 0..frames {
        for y in 0..h {
            for x in 0..w {
                put(sample(kind, (f, 0), (x, y)));
            }
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                put(sample(kind, (f, 1), (x, y)));
                put(sample(kind, (f, 2), (x, y)));
            }
        }
    }
    out
}

/// Every frame of `raw` coded on `threads` threads, a key picture every `interval`, 0 for
/// only the first.
pub fn encoded(
    settings: Settings,
    interval: usize,
    threads: usize,
    raw: &[u8],
) -> Result<Vec<Coded>, Error> {
    let bytes = if settings.bit_depth > 8 { 2 } else { 1 };
    let luma = (settings.width * settings.height) as usize * bytes;
    let mut coded = Vec::new();
    encode(
        settings,
        Threads::new(threads),
        &Limits::default(),
        |encoder| {
            for (n, frame) in raw.chunks_exact(luma * 3 / 2).enumerate() {
                let (y, uv) = frame.split_at(luma);
                encoder.push(&Frame { y, uv }, interval > 0 && n % interval == 0)?;
                coded.extend(std::iter::from_fn(|| encoder.take()));
            }
            encoder.finish()?;
            coded.extend(std::iter::from_fn(|| encoder.take()));
            Ok(())
        },
    )?;
    Ok(coded)
}

/// The stream `coded` makes and the reconstructions with it, in the order shown.
pub fn joined(coded: &[Coded]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let stream = coded.iter().flat_map(|c| c.data.clone()).collect();
    let mut coded: Vec<&Coded> = coded.iter().collect();
    coded.sort_by_key(|c| c.number);
    let frames = coded
        .iter()
        .map(|c| c.reconstruction.clone().unwrap_or_default());
    (stream, frames.collect())
}

/// What Pieria's decoder makes of `stream`, frame by frame; it must find nothing wrong with it.
pub fn decoded(stream: &[u8]) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let mut decoder = Decoder::new(&Limits::default());
    let mut sink = |f: &pieria_hevc::Frame<'_>| {
        frames.push(f.data.to_vec());
        Ok(())
    };
    for nal in annex_b(stream) {
        decoder.push(nal, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    let stats = decoder.stats();
    assert_eq!(
        (
            stats.damaged_slices,
            stats.concealed_blocks,
            stats.missing_references
        ),
        (0, 0, 0)
    );
    frames
}
