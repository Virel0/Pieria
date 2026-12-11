//! Laying pictures over a frame, and moving a picture within it.

use crate::Image;

/// Lays `images` over `frame`, RGBA pixels `width` × `height`, in order: each pixel becomes
/// the picture's (its colours already multiplied by its alpha, times the picture's `alpha`)
/// plus the frame's times what the picture lets through. The frame's alpha is treated the same
/// way. A picture is clipped to the frame and to the pixels it holds, whatever its place and
/// size say; a frame of the wrong length is left alone.
pub fn blend(frame: &mut [u8], width: u32, height: u32, images: &[Image]) {
    let (fw, fh) = (i64::from(width), i64::from(height));
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|p| p.checked_mul(4));
    if bytes != Some(frame.len() as u64) {
        return;
    }
    for image in images {
        let w = i64::from(image.width);
        if w == 0 {
            continue;
        }
        // The rows it holds, whatever its height says.
        let rows = i64::from(image.height).min(image.pixels.len() as i64 / (w * 4));
        let (x0, y0) = (i64::from(image.x), i64::from(image.y));
        // Its columns and rows inside the frame, in its own pixels.
        let (left, right) = ((-x0).clamp(0, w), (fw - x0).clamp(0, w));
        let (top, bottom) = ((-y0).clamp(0, rows), (fh - y0).clamp(0, rows));
        if left >= right {
            continue;
        }
        for row in top..bottom {
            let src = ((row * w + left) * 4) as usize..((row * w + right) * 4) as usize;
            let at = ((y0 + row) * fw + x0 + left) * 4;
            let dst = at as usize..(at + (right - left) * 4) as usize;
            let (Some(src), Some(dst)) = (image.pixels.get(src), frame.get_mut(dst)) else {
                continue;
            };
            over_row(src, dst, u32::from(image.alpha));
        }
    }
}

/// Lays one row of picture pixels over one row of the frame, at `opacity`.
fn over_row(src: &[u8], dst: &mut [u8], opacity: u32) {
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0)
    {
        let alpha = scale(u32::from(s[3]), opacity);
        if alpha == 0 {
            continue;
        }
        for (c, (&sc, dc)) in s.iter().zip(d.iter_mut()).enumerate() {
            let sc = if c == 3 {
                alpha
            } else {
                scale(u32::from(sc), opacity)
            };
            *dc = (sc + scale(u32::from(*dc), 255 - alpha)).min(255) as u8;
        }
    }
}

/// `a` × `b` / 255, rounded.
fn scale(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

/// `image` moved `dy` pixels down and cut to the frame `width` × `height`; None if nothing of
/// it is left inside.
pub(crate) fn moved(image: &Image, dy: i32, (width, height): (u32, u32)) -> Option<Image> {
    if dy == 0 {
        return Some(image.clone());
    }
    let top = i64::from(image.y) + i64::from(dy);
    let first = (-top).max(0) as u64;
    let last = (i64::from(height) - top).clamp(0, i64::from(image.height)) as u64;
    if first >= last || image.width == 0 || width == 0 {
        return None;
    }
    if first == 0 && last == u64::from(image.height) {
        return Some(Image {
            y: top as i32,
            ..image.clone()
        });
    }
    let row = u64::from(image.width) * 4;
    let pixels = image
        .pixels
        .get((first * row) as usize..(last * row) as usize)?;
    Some(Image {
        y: (top + first as i64) as i32,
        height: (last - first) as u32,
        pixels: pixels.into(),
        ..image.clone()
    })
}

#[cfg(test)]
mod tests;
