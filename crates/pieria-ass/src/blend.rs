//! Laying pictures over a frame, and moving a picture within it.

use crate::Image;

/// Lays `images` over `frame`, RGBA pixels `width` × `height`, in order: each pixel becomes
/// the picture's (its colours already multiplied by its alpha, times the picture's `alpha`)
/// plus the frame's times what the picture lets through. The frame's alpha is treated the same
/// way. A picture is clipped to the frame; a frame of the wrong length is left alone.
pub fn blend(frame: &mut [u8], width: u32, height: u32, images: &[Image]) {
    let (width, height) = (width as usize, height as usize);
    if frame.len() != width.saturating_mul(height).saturating_mul(4) {
        return;
    }
    for image in images {
        let opacity = u32::from(image.alpha);
        let (w, h) = (image.width as usize, image.height as usize);
        for row in 0..h {
            let y = i64::from(image.y) + row as i64;
            if y < 0 || y >= height as i64 {
                continue;
            }
            let x0 = i64::from(image.x);
            let left = (-x0).clamp(0, w as i64) as usize;
            let right = ((width as i64 - x0).clamp(0, w as i64)) as usize;
            let (Some(src), Some(dst)) = (
                image
                    .pixels
                    .get((row * w + left) * 4..(row * w + right) * 4),
                frame.get_mut(
                    (y as usize * width + (x0 + left as i64) as usize) * 4
                        ..(y as usize * width + (x0 + right as i64) as usize) * 4,
                ),
            ) else {
                continue;
            };
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0)
            {
                let alpha = scale(u32::from(s.get(3).copied().unwrap_or(0)), opacity);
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
