//! Subtitles over pictures that are turned after they're burned in: drawn for the upright picture,
//! each is turned the other way and laid where it comes out upright and in its place.

use std::sync::Arc;

use pieria_gpu::picture::burn::Bitmap;
use pieria_scale::Turn;

/// Turns the bitmaps of picture after picture.
pub(super) struct Turned {
    /// The turn the pictures are given afterwards.
    turn: Turn,
    /// The last picture's: what still shows in the next keeps the pixels made for it, which a GPU
    /// then holds already.
    last: Vec<Known>,
}

/// A bitmap's pixels as they were drawn.
struct Known {
    drawn: Arc<[u8]>,
    width: u32,
    /// The same, turned.
    turned: Arc<[u8]>,
}

impl Turned {
    pub(super) fn new(turn: Turn) -> Self {
        Self {
            turn,
            last: Vec::new(),
        }
    }

    /// The size to draw for, of pictures of `size` before they're turned.
    pub(super) fn upright(&self, size: [u32; 2]) -> [u32; 2] {
        self.turn.sides(size)
    }

    /// `drawn` for the upright picture of `within`, to lay over it before it's turned.
    pub(super) fn laid(&mut self, drawn: Vec<Bitmap>, within: [u32; 2]) -> Vec<Bitmap> {
        let back = self.turn.back();
        let before = std::mem::take(&mut self.last);
        drawn
            .into_iter()
            .map(|b| {
                let size = [b.width, b.height];
                let is = |k: &&Known| Arc::ptr_eq(&k.drawn, &b.pixels) && k.width == b.width;
                let known = self.last.iter().chain(&before).find(is);
                let pixels = match known {
                    Some(known) => Arc::clone(&known.turned),
                    None => {
                        let mut to = vec![0; b.pixels.len()];
                        let sides = size.map(|side| side as usize);
                        back.plane::<4>((&b.pixels, sides[0]), sides, &mut to);
                        to.into()
                    }
                };
                self.last.push(Known {
                    drawn: b.pixels,
                    width: b.width,
                    turned: Arc::clone(&pixels),
                });
                let ([x, y], [width, height]) =
                    (back.place([b.x, b.y], size, within), back.sides(size));
                Bitmap {
                    x,
                    y,
                    width,
                    height,
                    pixels,
                    alpha: b.alpha,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
