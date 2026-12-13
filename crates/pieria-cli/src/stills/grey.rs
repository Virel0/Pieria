//! The grey picture ffmpeg's `scale=W:H,format=gray` makes of a frame, as `black-frames`
//! measures it (`docs/observations/stills.md`). Untagged frames and those tagged with BT.601's
//! matrix give their luma, resized and widened to full range. Frames tagged with another matrix
//! (BT.709, BT.2020, SMPTE 240M, FCC) go through R'G'B' instead, at their own size: each
//! sample with the chroma sample over it, turned into R'G'B' with the frame's own matrix, each
//! kept within 0 to 255, and weighed with BT.601's luma weights; that grey picture is then
//! resized, and lowered by [`SHRINK_OFFSET`] where it shrinks either way and [`OFFSET`]
//! otherwise. Full-range frames give their luma as it is.

use super::picture::Planes;
use super::scale::{Range, resize, resize_values};

/// How far ffmpeg's grey of a tagged frame comes out below the model where the picture shrinks,
/// in levels: flat frames bounded it between 1.79 and 1.94.
const SHRINK_OFFSET: f64 = 1.85;

/// The same where it doesn't shrink: the value that matched most samples of a clip enlarged.
const OFFSET: f64 = 0.3;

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
    let chroma = |plane: &[u8], x: usize, y: usize| {
        let at = (y * ch / h.max(1)) * cw + x * cw / w.max(1);
        f64::from(plane.get(at).copied().unwrap_or(128))
    };
    let full: Vec<f64> = p
        .luma
        .iter()
        .enumerate()
        .map(|(i, &y)| {
            let (x, row) = (i % w.max(1), i / w.max(1));
            let luma = (f64::from(y) - 16.0) * 255.0 / 219.0;
            let pb = (chroma(&p.cb, x, row) - 128.0) * 255.0 / 224.0;
            let pr = (chroma(&p.cr, x, row) - 128.0) * 255.0 / 224.0;
            let r = luma + 2.0 * (1.0 - kr) * pr;
            let b = luma + 2.0 * (1.0 - kb) * pb;
            let g = (luma - kr * r - kb * b) / kg;
            [r, g, b]
                .iter()
                .zip(GREY)
                .map(|(&c, weight)| c.clamp(0.0, 255.0) * weight)
                .sum()
        })
        .collect();
    let offset = if to.0 < w || to.1 < h {
        SHRINK_OFFSET
    } else {
        OFFSET
    };
    resize_values(&full, p.size, to)
        .iter()
        .map(|v| (v - offset + 0.5).floor().clamp(0.0, 255.0) as u8)
        .collect()
}

#[cfg(test)]
mod tests;
