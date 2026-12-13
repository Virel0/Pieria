//! The grey picture ffmpeg's `scale=W:H,format=gray` makes of a frame, as `black-frames`
//! measures it (`docs/observations/stills.md`). Untagged frames and those tagged with BT.601's
//! matrix give their luma, resized and widened to full range. Frames tagged with another matrix
//! (BT.709, BT.2020, SMPTE 240M, FCC) go through R'G'B' instead, at their own size: each
//! sample with the chroma sample over it, turned into R'G'B' with the frame's own matrix, each
//! kept within 0 to 255, and weighed with BT.601's luma weights; that grey picture is then
//! resized and lowered by an offset that grows with how far it shrinks ([`OFFSETS`]), as Melete's
//! ffmpeg (jellyfin-ffmpeg 8.1.3) does. Other ffmpeg versions differ here: 9.0.2 lowered every
//! shrink by about 1.85. Full-range frames give their luma as it is.

use super::picture::Planes;
use super::scale::{Range, resize, resize_values};

/// How far ffmpeg's grey of a tagged frame comes out below the model, by how many times the
/// picture shrinks (the larger of the two sides' ratios, 1 where it doesn't): flat greys from
/// 40 to 200, each source width shrunk to 160 by Melete's ffmpeg (jellyfin-ffmpeg 8.1.3), on
/// average. Between ratios it's interpolated, past the last carried on as its last step does.
const OFFSETS: [(f64, f64); 11] = [
    (1.0, 0.46),
    (1.5, 1.21),
    (2.0, 1.46),
    (3.0, 1.71),
    (4.0, 1.96),
    (6.0, 1.71),
    (8.0, 2.46),
    (9.0, 2.21),
    (12.0, 4.21),
    (16.0, 5.46),
    (24.0, 7.21),
];

/// [`OFFSETS`] at `ratio`.
fn offset(ratio: f64) -> f64 {
    let mut below = (1.0, 0.46);
    for &(r, o) in &OFFSETS {
        if ratio <= r {
            let span = r - below.0;
            return if span > 0.0 {
                below.1 + (o - below.1) * (ratio - below.0) / span
            } else {
                o
            };
        }
        below = (r, o);
    }
    // Past the table: on as its last step goes, (16, 5.46) to (24, 7.21).
    7.21 + (ratio - 24.0) * (7.21 - 5.46) / 8.0
}

/// BT.601's luma weights, which ffmpeg's grey takes R'G'B' with.
const GREY: [f64; 3] = [0.299, 0.587, 0.114];

/// `Kr` and `Kb` of the matrix ITU-T H.273 numbers `matrix`, where ffmpeg's grey goes through
/// R'G'B' for it.
fn weights(matrix: u8) -> Option<(f64, f64)> {
    match matrix {
        1 => Some((0.2126, 0.0722)),
        4 => Some((0.30, 0.11)),
        7 => Some((0.212, 0.087)),
        9 | 10 => Some((0.2627, 0.0593)),
        _ => None,
    }
}

/// `p` as ffmpeg's grey of it at `to`, for a frame whose matrix is `matrix` (ITU-T H.273's
/// numbers, none if not given) and whose samples are full range or not.
pub(crate) fn grey(
    p: &Planes,
    to: (usize, usize),
    matrix: Option<u8>,
    full_range: bool,
) -> Vec<u8> {
    if full_range {
        return resize(&p.luma, p.size, to, Range::Same);
    }
    let Some((kr, kb)) = matrix.and_then(weights) else {
        return resize(&p.luma, p.size, to, Range::LumaToFull);
    };
    let kg = 1.0 - kr - kb;
    let ((w, h), (cw, ch)) = (p.size, p.chroma_size);
    // The chroma sample over each column, worked out once.
    let columns: Vec<usize> = (0..w).map(|x| x * cw / w.max(1)).collect();
    let mut full = Vec::with_capacity(w * h);
    for (row, line) in p.luma.chunks(w.max(1)).enumerate() {
        let at = row * ch / h.max(1) * cw;
        let (cb, cr) = (
            p.cb.get(at..at + cw).unwrap_or_default(),
            p.cr.get(at..at + cw).unwrap_or_default(),
        );
        for (&y, &x) in line.iter().zip(&columns) {
            let chroma = |plane: &[u8]| f64::from(plane.get(x).copied().unwrap_or(128)) - 128.0;
            let luma = (f64::from(y) - 16.0) * 255.0 / 219.0;
            let (pb, pr) = (chroma(cb) * 255.0 / 224.0, chroma(cr) * 255.0 / 224.0);
            let r = luma + 2.0 * (1.0 - kr) * pr;
            let b = luma + 2.0 * (1.0 - kb) * pb;
            let g = (luma - kr * r - kb * b) / kg;
            full.push(
                r.clamp(0.0, 255.0) * GREY[0]
                    + g.clamp(0.0, 255.0) * GREY[1]
                    + b.clamp(0.0, 255.0) * GREY[2],
            );
        }
    }
    let ratio = (w as f64 / to.0.max(1) as f64).max(h as f64 / to.1.max(1) as f64);
    let offset = offset(ratio.max(1.0));
    resize_values(&full, p.size, to)
        .iter()
        .map(|v| (v - offset + 0.5).floor().clamp(0.0, 255.0) as u8)
        .collect()
}

#[cfg(test)]
mod tests;
