//! What the integration tests share: the moving pictures `files/make.sh` makes, and encoding
//! them.

use pieria_core::{Error, Limits, Threads};
use pieria_h264enc::{Coded, Frame, Settings, encode};

/// `T(t, P, A)` of `files/make.sh`: a triangle wave of period `p` from 0 to `a`.
fn tri(t: i64, p: i64, a: i64) -> i64 {
    (2 * t.rem_euclid(p) - p).abs() * a / p
}

/// Sample (`x`, `y`) of plane `p` of frame `f` of `size`, as `files/make.sh` says.
fn sample(kind: &str, size: (i64, i64), (f, p): (i64, i64), (x, y): (i64, i64)) -> u8 {
    if kind == "noise" {
        let n = 2_654_435_761 * x + 2_246_822_519 * y + 3_266_489_917 * p + 668_265_263 * f;
        let n = n & 0xFFFF_FFFF;
        return (n ^ n >> 15) as u8;
    }
    let s = if p == 0 { 1 } else { 2 };
    let (gx, gy) = (16 * s * x, 16 * s * y);
    let kind = match kind {
        "cuts" if f / 9 % 2 == 1 => return 255 - sample("parts", size, (f, p), (x, y)),
        _ => kind,
    };
    let (gx, gy) = match kind {
        "zoom" => {
            let at = |g: i64, side: i64| (64 * g + 8 * side * f).div_euclid(64 + f);
            (at(gx, size.0), at(gy, size.1))
        }
        "parts" if (s * x / 24 + s * y / 24) % 2 == 1 => (gx - 52 * f, gy + 32 * f),
        _ => (gx + 38 * f, gy - 26 * f),
    };
    let waves = tri(gx, 640, 90) + tri(gy + gx.div_euclid(3), 448, 70);
    (20 + waves + tri(gx - 2 * gy + 448 * p, 1024, 60)) as u8
}

/// The frames `files/make.sh` makes for `kind`, as raw `nv12`.
pub fn moving(kind: &str, width: u32, height: u32, frames: i64) -> Vec<u8> {
    let (w, h) = (i64::from(width), i64::from(height));
    let mut out = Vec::new();
    for f in 0..frames {
        let luma = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
        out.extend(luma.map(|at| sample(kind, (w, h), (f, 0), at)));
        let chroma = (0..h / 2).flat_map(|y| (0..w / 2).map(move |x| (x, y)));
        out.extend(chroma.flat_map(|at| [1, 2].map(|p| sample(kind, (w, h), (f, p), at))));
    }
    out
}

/// `coded`'s reconstructions in the order shown.
pub fn shown(coded: &[Coded]) -> Vec<u8> {
    let mut coded: Vec<&Coded> = coded.iter().collect();
    coded.sort_by_key(|c| c.number);
    let frames = coded.iter().map(|c| c.reconstruction.as_deref());
    frames
        .map(Option::unwrap_or_default)
        .collect::<Vec<_>>()
        .concat()
}

/// Every frame of `raw` coded on `threads` threads, a key picture every `interval`, 0 for
/// only the first.
pub fn encoded(
    settings: Settings,
    interval: usize,
    threads: usize,
    raw: &[u8],
) -> Result<Vec<Coded>, Error> {
    let luma = (settings.width * settings.height) as usize;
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
