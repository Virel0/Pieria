//! What a macroblock row needs of the one above, passed on macroblock by macroblock while both
//! are being coded.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering, fence};

use crate::mb::Vector;
use crate::mvpred::Motion;

/// The bottom of a macroblock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bottom {
    /// Its last luma line and those of Cb and Cr, before deblocking.
    pub(crate) y: [u8; 16],
    pub(crate) c: [[u8; 8]; 2],
    /// Its lower two 8x8 blocks, by list.
    pub(crate) motion: [[Motion; 2]; 2],
    /// Its lower 4x4 blocks' prediction modes, as [`crate::analyse::Near`] gives them.
    pub(crate) modes: [u8; 4],
    /// Its [`crate::analyse::Coded::direct`].
    pub(crate) direct: Option<u32>,
    /// About how many bits it and the macroblocks to its left take, and would at the picture's
    /// own quantiser.
    pub(crate) bits: [u32; 2],
    /// Whether it or any that was known of when it was coded has more bins than its bits allow.
    pub(crate) dense: bool,
}

/// A [`Bottom`] in words that any thread may write and read, which order nothing by themselves:
/// [`Line`]'s count does. A cache line's worth, so that neighbours don't contend.
#[derive(Debug, Default)]
#[repr(align(64))]
struct Slot([AtomicU64; 8]);

/// What macroblocks took, in bits or in bins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Measure {
    Bits,
    Bins,
}

/// What a macroblock and others before it took, and would at their picture's own quantiser, in
/// bits and in bins.
pub(crate) type Sums = [[u64; 2]; 2];

/// What a slot has no room for: the sums of [`Line::all`], and [`Bottom::bits`] for bins.
#[derive(Debug, Default)]
struct More {
    all: [[AtomicU64; 2]; 2],
    bins: AtomicU64,
}

/// The bottoms of a macroblock row, and how many of them are there.
#[derive(Debug, Default)]
pub(crate) struct Line {
    slots: Vec<Slot>,
    more: Vec<More>,
    done: AtomicUsize,
    /// How many of them the row below waits for, if it does.
    wanted: AtomicUsize,
}

impl Line {
    /// The bytes a macroblock takes.
    pub(crate) const MEMORY: usize = size_of::<Slot>() + size_of::<More>();

    pub(crate) fn new(columns: usize) -> Self {
        Self {
            slots: std::iter::repeat_with(Slot::default)
                .take(columns)
                .collect(),
            more: std::iter::repeat_with(More::default)
                .take(columns)
                .collect(),
            done: AtomicUsize::new(0),
            wanted: AtomicUsize::new(0),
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

    /// Has [`Line::awaited`] say so when `count` macroblocks are done. If they are by now it may not,
    /// but [`Line::done`] says so after this.
    pub(crate) fn want(&self, count: usize) {
        self.wanted.store(count, Ordering::Relaxed);
        // Either this thread sees the macroblock the other adds, or the other what is wanted.
        fence(Ordering::SeqCst);
    }

    /// Whether the macroblock just added is the last one that the row below waits for.
    pub(crate) fn awaited(&self) -> bool {
        fence(Ordering::SeqCst);
        self.wanted.load(Ordering::Relaxed) == self.done.load(Ordering::Relaxed)
    }

    /// Adds the next macroblock's, the bins up to it as [`Bottom::bits`] has the bits, and what
    /// [`Line::all`] is to give.
    pub(crate) fn push(&self, bottom: &Bottom, bins: [u32; 2], all: Sums) {
        let column = self.done.load(Ordering::Relaxed);
        let Some(Slot(words)) = self.slots.get(column) else {
            return;
        };
        let ([y0, y1], [u, v]) = (halves(bottom.y), bottom.c);
        let uses = |m: Motion| u8::from(matches!(m, Motion::Moves(_)));
        let vectors = bottom.motion.map(|list| {
            packed(list.map(|m| match m {
                Motion::Moves(v) => v,
                _ => [0; 2],
            }))
        });
        let [[a, b], [c, d]] = bottom.motion.map(|list| list.map(uses));
        // A mode takes four bits, and no cost is 0.
        let [m0, m1, m2, m3] = bottom.modes;
        let uses = a | b << 1 | c << 2 | d << 3;
        let info = [m0 | m1 << 4, m2 | m3 << 4, uses, bottom.dense.into()];
        let info = [u32::from_le_bytes(info), bottom.direct.unwrap_or(0)];
        let [past, ahead] = vectors;
        let values = [
            u64::from_le_bytes(y0),
            u64::from_le_bytes(y1),
            u64::from_le_bytes(u),
            u64::from_le_bytes(v),
            past,
            ahead,
            together(info),
            together(bottom.bits),
        ];
        for (word, value) in words.iter().zip(values) {
            word.store(value, Ordering::Relaxed);
        }
        if let Some(more) = self.more.get(column) {
            for (place, all) in more.all.as_flattened().iter().zip(all.as_flattened()) {
                place.store(*all, Ordering::Relaxed);
            }
            more.bins.store(together(bins), Ordering::Relaxed);
        }
        self.done.store(column + 1, Ordering::Release);
    }

    /// Macroblock `column`'s, once [`Line::done`] says it is there.
    pub(crate) fn get(&self, column: usize) -> Option<Bottom> {
        let Slot(words) = self.slots.get(column)?;
        let [y0, y1, u, v, past, ahead, info, bits] =
            words.each_ref().map(|w| w.load(Ordering::Relaxed));
        let mut y = [0; 16];
        for (y, s) in y
            .iter_mut()
            .zip([y0, y1].map(u64::to_le_bytes).as_flattened())
        {
            *y = *s;
        }
        let [info, direct] = apart(info);
        let [m01, m23, uses, dense] = info.to_le_bytes();
        let motion = |vectors: u64, uses: u8| {
            let [x, y] = unpacked(vectors).map(Motion::Moves);
            let [first, second] = [uses & 1 != 0, uses & 2 != 0];
            let of = |uses, m| if uses { m } else { Motion::Without };
            [of(first, x), of(second, y)]
        };
        Some(Bottom {
            y,
            c: [u.to_le_bytes(), v.to_le_bytes()],
            motion: [motion(past, uses), motion(ahead, uses >> 2)],
            modes: [m01 & 15, m01 >> 4, m23 & 15, m23 >> 4],
            direct: (direct != 0).then_some(direct),
            bits: apart(bits),
            dense: dense != 0,
        })
    }

    /// What the first `count` macroblocks took and would at their picture's own quantiser, once
    /// they are done.
    pub(crate) fn row(&self, measure: Measure, count: usize) -> [u64; 2] {
        let Some(at) = count.checked_sub(1) else {
            return [0; 2];
        };
        let word = match measure {
            Measure::Bits => self.slots.get(at).map(|Slot([.., bits])| bits),
            Measure::Bins => self.more.get(at).map(|more| &more.bins),
        };
        apart(word.map_or(0, |word| word.load(Ordering::Relaxed))).map(u64::from)
    }

    /// The same of them and of all rows above, of each one macroblock more than of the one below
    /// it as far as it goes: those that are known of when the last of them is coded.
    pub(crate) fn all(&self, measure: Measure, count: usize) -> [u64; 2] {
        let more = count.checked_sub(1).and_then(|at| self.more.get(at));
        let Some(More {
            all: [bits, bins], ..
        }) = more
        else {
            return [0; 2];
        };
        let all = match measure {
            Measure::Bits => bits,
            Measure::Bins => bins,
        };
        all.each_ref().map(|sum| sum.load(Ordering::Relaxed))
    }
}

/// Sixteen samples as two eights.
fn halves(y: [u8; 16]) -> [[u8; 8]; 2] {
    let (halves, _) = y.as_chunks::<8>();
    halves.first_chunk().copied().unwrap_or_default()
}

fn together([a, b]: [u32; 2]) -> u64 {
    u64::from(a) << 32 | u64::from(b)
}

fn apart(word: u64) -> [u32; 2] {
    [(word >> 32) as u32, word as u32]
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
                motion: [
                    [Motion::Moves([-5, 300]), Motion::Moves([8191, -8192])],
                    [Motion::Without, Motion::Moves([-1, 0])],
                ],
                modes: [0, 8, 2, 3],
                direct: Some(1 << 24),
                bits: [70_000, 90_000],
                dense: true,
            },
            Bottom {
                y,
                c: [[1; 8]; 2],
                motion: [[Motion::Without; 2]; 2],
                modes: [2; 4],
                direct: None,
                bits: [1 << 30, u32::MAX],
                dense: false,
            },
        ];
        let bins = [[50_000, 1 << 31], [u32::MAX, 1]];
        for (i, (b, bins)) in bottoms.iter().zip(bins).enumerate() {
            assert_eq!(line.done(), i);
            line.push(b, bins, [[i as u64, 1 << 40], [7, 8]]);
        }
        assert_eq!([0, 1].map(|i| line.get(i)), bottoms.map(Some));
        assert_eq!(line.get(2), None);
        let row = |measure| [0, 1, 2].map(|n| line.row(measure, n));
        let bits = [[0; 2], [70_000, 90_000], [1 << 30, u32::MAX.into()]];
        assert_eq!(row(Measure::Bits), bits);
        let bins = [[0; 2], [50_000, 1 << 31], [u32::MAX.into(), 1]];
        assert_eq!(row(Measure::Bins), bins);
        let all = |measure| [0, 1, 2].map(|n| line.all(measure, n));
        assert_eq!(all(Measure::Bits), [[0; 2], [0, 1 << 40], [1, 1 << 40]]);
        assert_eq!(all(Measure::Bins), [[0; 2], [7, 8], [7, 8]]);
    }
}
