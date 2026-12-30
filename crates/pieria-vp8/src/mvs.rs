//! Motion vectors (RFC 6386, 16.3, 16.4 and 17): how they are read, and the ones nearby that they
//! are read against.

use crate::boolean::{Bits, What};
use crate::tables::{MOTION_PROBS, MvProbs, PART_PROBS, SHORT_MV_TREE};

/// A motion vector, in quarters of a luma sample: how far down and across from a block the samples
/// it is predicted from are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(align(4))]
pub(crate) struct Mv {
    pub(crate) row: i16,
    pub(crate) col: i16,
}

impl Mv {
    pub(crate) fn is_zero(self) -> bool {
        self == Self::default()
    }

    /// The sum of the two; vectors past 16 bits, which no real stream has, wrap.
    pub(crate) fn plus(self, other: Self) -> Self {
        Self {
            row: self.row.wrapping_add(other.row),
            col: self.col.wrapping_add(other.col),
        }
    }

    fn negated(self) -> Self {
        Self {
            row: self.row.wrapping_neg(),
            col: self.col.wrapping_neg(),
        }
    }

    /// Reads a vector (17.1), its part down first.
    pub(crate) fn read<B: Bits>(bits: &mut B, probs: &[MvProbs; 2]) -> Self {
        bits.about(What::Mv);
        let [down, across] = probs;
        let row = component(bits, down);
        Self {
            row,
            col: component(bits, across),
        }
    }
}

/// Reads one part of a vector.
fn component<B: Bits>(bits: &mut B, probs: &MvProbs) -> i16 {
    let [long, sign, tree @ ..] = probs;
    let (tree, each) = tree.split_at(7);
    let bit =
        |bits: &mut B, i: usize| i16::from(bits.read(each.get(i).copied().unwrap_or(128))) << i;
    let size = if bits.read(*long) {
        // The low bits first, then the high ones from the top, and the bit in between last: a long
        // part is 8 at least, so that bit is left out where no higher one is set.
        let mut size = (0..3).fold(0, |a, i| a + bit(bits, i));
        size = (4..10).rev().fold(size, |a, i| a + bit(bits, i));
        if size < 16 {
            size + 8
        } else {
            size + bit(bits, 3)
        }
    } else {
        i16::from(bits.tree(&SHORT_MV_TREE, tree))
    };
    if size != 0 && bits.read(*sign) {
        -size
    } else {
        size
    }
}

/// What later macroblocks need to know of one.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Neighbour {
    /// The frame it is predicted from: 0 for its own, 1 for the last, 2 for the golden and 3 for
    /// the altref frame.
    pub(crate) reference: u8,
    pub(crate) split: bool,
    /// Its vector, or the last of its subblocks'.
    pub(crate) mv: Mv,
    /// The vectors of its lowest and rightmost subblocks.
    pub(crate) bottom: [Mv; 4],
    pub(crate) right: [Mv; 4],
}

/// How far a macroblock's vectors may point before those read against are held back: each part's
/// least and most.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reach {
    rows: [i16; 2],
    cols: [i16; 2],
}

impl Reach {
    /// That of the macroblock at `at`, across and down, in a frame of `mbs`: as far as one macroblock
    /// past its edges (`docs/observations/vp8.md`), in quarters of a sample.
    pub(crate) fn of(at: [usize; 2], mbs: [usize; 2]) -> Self {
        let [cols, rows] = [0, 1].map(|i| {
            let (at, mbs) = if i == 0 {
                (at[0], mbs[0])
            } else {
                (at[1], mbs[1])
            };
            let (at, last) = (at as i32, mbs as i32 - 1);
            let held = |v: i32| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            [held(-(at + 1) * 64), held((last - at + 1) * 64)]
        });
        Self { rows, cols }
    }

    fn hold(&self, mv: Mv) -> Mv {
        Mv {
            row: mv.row.clamp(self.rows[0], self.rows[1]),
            col: mv.col.clamp(self.cols[0], self.cols[1]),
        }
    }
}

/// The vectors found near a macroblock (16.3).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Near {
    pub(crate) nearest: Mv,
    pub(crate) near: Mv,
    /// The one new vectors are read against.
    pub(crate) best: Mv,
    /// The probabilities of the ways a vector is given.
    pub(crate) probs: [u8; 4],
}

impl Near {
    /// Looks at the macroblocks `above`, to the `left` and at the `corner` between them, for one
    /// predicted from `reference`.
    pub(crate) fn find(
        [above, left, corner]: [&Neighbour; 3],
        reference: u8,
        sign_bias: &[bool; 4],
        reach: &Reach,
    ) -> Self {
        let turned = |r: u8| sign_bias.get(usize::from(r)).copied().unwrap_or(false);
        // The vectors found, after a zero, and what speaks for each.
        let mut found = [Mv::default(); 4];
        let mut votes = [0u8; 4];
        let mut last = 0;
        for (mb, weight) in [(above, 2), (left, 2), (corner, 1)] {
            if mb.reference == 0 {
                continue;
            }
            let mut slot = 0;
            if !mb.mv.is_zero() {
                let mv = if turned(mb.reference) == turned(reference) {
                    mb.mv
                } else {
                    mb.mv.negated()
                };
                if found.get(last) != Some(&mv) {
                    last += 1;
                    if let Some(to) = found.get_mut(last) {
                        *to = mv;
                    }
                }
                slot = last;
            }
            if let Some(votes) = votes.get_mut(slot) {
                *votes += weight;
            }
        }
        // Three vectors, the last the same as the first: it speaks for that one.
        if votes[3] > 0 && found[3] == found[1] {
            votes[1] += 1;
        }
        votes[3] = 2 * (u8::from(above.split) + u8::from(left.split)) + u8::from(corner.split);
        if votes[2] > votes[1] {
            votes.swap(1, 2);
            found.swap(1, 2);
        }
        if votes[1] >= votes[0] {
            found[0] = found[1];
        }
        let [best, nearest, near] = [found[0], found[1], found[2]].map(|mv| reach.hold(mv));
        let mut probs = [0; 4];
        for (i, (prob, &votes)) in probs.iter_mut().zip(&votes).enumerate() {
            let row = MOTION_PROBS.get(usize::from(votes));
            *prob = row.and_then(|row| row.get(i)).copied().unwrap_or(128);
        }
        Self {
            nearest,
            near,
            best,
            probs,
        }
    }
}

/// The probabilities of how a part's vector is given, by the vectors `left` of and `above` its first
/// subblock (16.4).
pub(crate) fn part_probs(left: Mv, above: Mv) -> &'static [u8; 3] {
    let [apart, left_zero, above_zero, same, both_zero] = &PART_PROBS;
    if left == above {
        if above.is_zero() { both_zero } else { same }
    } else if above.is_zero() {
        above_zero
    } else if left.is_zero() {
        left_zero
    } else {
        apart
    }
}

#[cfg(test)]
mod tests;
