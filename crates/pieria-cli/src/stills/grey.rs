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
/// picture shrinks (the larger of the two sides' ratios, 1 where it doesn't): the mean over 24
/// flat greys from 30 to 214 of each source size shrunk to 160 wide by Melete's ffmpeg
/// (jellyfin-ffmpeg 8.1.3). It isn't monotonic, and sizes measured between two others don't
/// follow a line between them (720×576 gave 1.22, not the 1.57 of its neighbours): it depends on
/// the exact size. Between points it's interpolated; past the last it holds at the last.
const OFFSETS: [(f64, f64); 20] = [
    (1.0, 0.51),
    (1.25, 1.30),
    (1.5, 1.34),
    (2.0, 1.55),
    (3.0, 1.59),
    (3.5, 1.92),
    (4.0, 2.01),
    (4.5, 1.22),
    (5.0, 1.13),
    (5.34, 1.59),
    (6.0, 1.72),
    (6.4, 1.84),
    (7.0, 1.67),
    (8.0, 2.30),
    (9.0, 2.30),
    (10.0, 2.88),
    (12.0, 4.26),
    (12.8, 3.80),
    (16.0, 5.63),
    (24.0, 7.80),
];

/// [`OFFSETS`] at `ratio`: interpolated between measured ratios, held at the ends.
fn offset(ratio: f64) -> f64 {
    let mut below = (1.0, 0.51);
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
    below.1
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
