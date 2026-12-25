//! What a macroblock row needs of the one above, passed on macroblock by macroblock while both
//! are being coded.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crate::mb::Vector;
use crate::mvpred::Motion;

/// The bottom of a macroblock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bottom {
    /// Its last luma line and those of Cb and Cr, before deblocking.
    pub(crate) y: [u8; 16],
    pub(crate) c: [[u8; 8]; 2],
    /// Its lower two 8x8 blocks.
    pub(crate) motion: [Motion; 2],
    /// Its lower 4x4 blocks' prediction modes, as [`crate::analyse::Near`] gives them.
    pub(crate) modes: [u8; 4],
}

/// A [`Bottom`] in words that any thread may write and read, which order nothing by themselves:
/// [`Line`]'s count does. A cache line's worth, so that neighbours don't contend.
#[derive(Debug, Default)]
#[repr(align(64))]
struct Slot([AtomicU64; 6]);

/// The bottoms of a macroblock row, and how many of them are there.
#[derive(Debug, Default)]
pub(crate) struct Line {
    slots: Vec<Slot>,
    done: AtomicUsize,
}

impl Line {
    pub(crate) fn new(columns: usize) -> Self {
        Self {
            slots: std::iter::repeat_with(Slot::default)
                .take(columns)
                .collect(),
            done: AtomicUsize::new(0),
        }
    }

    /// How many macroblocks the row has.
    pub(crate) fn columns(&self) -> usize {
        self.slots.len()
    }

    /// How many macroblocks of the row are done, from the left.
    pub(crate) fn done(&self) -> usize {
        self.done.load(Ordering::Acquire)
    }

    /// Adds the next macroblock's.
    pub(crate) fn push(&self, bottom: &Bottom) {
        let column = self.done.load(Ordering::Relaxed);
        let Some(Slot(words)) = self.slots.get(column) else {
            return;
        };
        let ([y0, y1], [u, v]) = (halves(bottom.y), bottom.c);
        let inter = matches!(bottom.motion, [Motion::Moves(_), _]);
        let vectors = bottom.motion.map(|m| match m {
            Motion::Moves(v) => v,
            _ => [0; 2],
        });
        let [m0, m1, m2, m3] = bottom.modes;
        let info = [m0, m1, m2, m3, u8::from(inter), 0, 0, 0];
        let values = [
            u64::from_le_bytes(y0),
            u64::from_le_bytes(y1),
            u64::from_le_bytes(u),
            u64::from_le_bytes(v),
            packed(vectors),
            u64::from_le_bytes(info),
        ];
        for (word, value) in words.iter().zip(values) {
            word.store(value, Ordering::Relaxed);
        }
        self.done.store(column + 1, Ordering::Release);
    }

    /// Macroblock `column`'s, once [`Line::done`] says it is there.
    pub(crate) fn get(&self, column: usize) -> Option<Bottom> {
        let Slot(words) = self.slots.get(column)?;
        let [y0, y1, u, v, vectors, info] = words.each_ref().map(|w| w.load(Ordering::Relaxed));
        let mut y = [0; 16];
        for (y, s) in y
            .iter_mut()
            .zip([y0, y1].map(u64::to_le_bytes).as_flattened())
        {
            *y = *s;
        }
        let [m0, m1, m2, m3, inter, ..] = info.to_le_bytes();
        let motion = if inter == 1 {
            unpacked(vectors).map(Motion::Moves)
        } else {
            [Motion::Intra; 2]
        };
        Some(Bottom {
            y,
            c: [u.to_le_bytes(), v.to_le_bytes()],
            motion,
            modes: [m0, m1, m2, m3],
        })
    }
}

/// Sixteen samples as two eights.
fn halves(y: [u8; 16]) -> [[u8; 8]; 2] {
    let (halves, _) = y.as_chunks::<8>();
    halves.first_chunk().copied().unwrap_or_default()
}

fn packed([[a, b], [c, d]]: [Vector; 2]) -> u64 {
    [a, b, c, d]
        .iter()
        .fold(0, |word, &v| word << 16 | u64::from(v as u16))
}

fn unpacked(word: u64) -> [Vector; 2] {
    let at = |shift: u32| (word >> shift) as u16 as i16;
    [[at(48), at(32)], [at(16), at(0)]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bottom_comes_back_whole() {
        let line = Line::new(2);
        let y = std::array::from_fn(|i| 17 * i as u8);
        let bottoms = [
            Bottom {
                y,
                c: [[7; 8], [0, 1, 2, 3, 4, 5, 6, 255]],
                motion: [Motion::Moves([-5, 300]), Motion::Moves([8191, -8192])],
                modes: [0, 8, 2, 3],
            },
            Bottom {
                y,
                c: [[1; 8]; 2],
                motion: [Motion::Intra; 2],
                modes: [2; 4],
            },
        ];
        for (i, b) in bottoms.iter().enumerate() {
            assert_eq!(line.done(), i);
            line.push(b);
        }
        assert_eq!([0, 1].map(|i| line.get(i)), bottoms.map(Some));
        assert_eq!(line.get(2), None);
    }
}
