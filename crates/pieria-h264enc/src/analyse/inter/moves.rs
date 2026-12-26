//! An inter prediction as it is being chosen: its lists and vectors, what later macroblocks see
//! of them, and the chroma they predict.

use super::super::difference;
use crate::blocks::place;
use crate::interp::chroma;
use crate::mb::{BOTH, Kind, Lists, PAST, Split, Vector};
use crate::motion::Search;
use crate::mvpred::Motion;
use crate::pixels::mean;

/// Bits of an inter type, but for those of its parts, about: in a B picture with what it costs the
/// macroblocks after it that their vectors are no longer the one direct prediction goes by.
pub(super) fn split_bits(b: bool, split: Split) -> u32 {
    match (b, split) {
        (false, Split::Whole) => 1,
        (false, Split::Quarters) => 7,
        (false, _) => 3,
        (true, Split::Whole) => 4,
        (true, _) => 6,
    }
}

/// Bits a B partition takes to say that it predicts from `lists`, about.
pub(super) fn list_bits(split: Split, lists: Lists) -> u32 {
    match (split, lists) {
        (Split::Whole, BOTH) => 6,
        (Split::Quarters, BOTH) => 5,
        (Split::Whole | Split::Quarters, _) => 3,
        _ => 0,
    }
}

/// An inter prediction chosen.
#[derive(Debug, Clone, Copy)]
pub(super) struct Moves {
    pub(super) kind: Kind,
    pub(super) lists: [Lists; 4],
    /// The 8x8 blocks that are direct, as bits.
    pub(super) direct: u8,
    /// By list.
    pub(super) mv: [[Vector; 4]; 2],
    pub(super) mvd: [[Vector; 4]; 2],
    pub(super) y: [[u8; 16]; 16],
    /// Its transformed differences' sum.
    pub(super) apart: u32,
    pub(super) cost: u32,
}

impl Moves {
    /// Counts a partition's transformed differences and its cost.
    pub(super) fn add(&mut self, apart: u32, cost: u32) {
        self.apart += apart;
        self.cost += cost;
    }

    /// Gives the partition of `split` whose first 8x8 block is `first` its lists and, of those
    /// `lists` uses, its vectors.
    pub(super) fn take(
        &mut self,
        first: usize,
        split: Split,
        lists: Lists,
        mv: [Vector; 2],
        expected: [Vector; 2],
    ) {
        for &b in split.covered() {
            if let Some(into) = self.lists.get_mut(first + b) {
                *into = lists;
            }
        }
        let both = self.mv.iter_mut().zip(&mut self.mvd);
        for (list, ((into, mvd), (mv, expected))) in
            both.zip(mv.into_iter().zip(expected)).enumerate()
        {
            if lists >> list & 1 == 0 {
                continue;
            }
            for &b in split.covered() {
                if let Some(into) = into.get_mut(first + b) {
                    *into = mv;
                }
            }
            if let Some(mvd) = mvd.get_mut(first) {
                *mvd = difference(mv, expected);
            }
        }
    }

    /// Each 8x8 block as the prediction of later ones sees it, by list.
    pub(super) fn motion(&self) -> [[Motion; 4]; 2] {
        motion(&self.lists, &self.mv)
    }
}

/// Each 8x8 block of an inter macroblock as vector prediction sees it, by list.
pub(crate) fn motion(lists: &[Lists; 4], mv: &[[Vector; 4]; 2]) -> [[Motion; 4]; 2] {
    let mut out = [[Motion::Without; 4]; 2];
    for (list, (out, mv)) in out.iter_mut().zip(mv).enumerate() {
        for ((out, &mv), lists) in out.iter_mut().zip(mv).zip(lists) {
            if lists >> list & 1 == 1 {
                *out = Motion::Moves(mv);
            }
        }
    }
    out
}

/// Both chroma components predicted by the lists and vectors of the 8x8 luma blocks.
pub(super) fn chroma_by(
    searches: &[Search<'_>; 2],
    lists: &[Lists; 4],
    mv: &[[Vector; 4]; 2],
) -> [[[u8; 8]; 8]; 2] {
    let [first, ..] = *lists;
    let whole = *lists == [first; 4] && mv.iter().all(|mv| *mv == [mv[0]; 4]);
    [0, 1].map(|plane| {
        if whole {
            return chroma_part(searches, plane, (0, 0), first, mv.map(|[mv, ..]| mv));
        }
        let mut out = [[0; 8]; 8];
        for (b, &lists) in lists.iter().enumerate() {
            let at = (b % 2 * 4, b / 2 * 4);
            let mv = mv.map(|mv| mv.get(b).copied().unwrap_or_default());
            let block: [[u8; 4]; 4] = chroma_part(searches, plane, at, lists, mv);
            place(&mut out, at, &block);
        }
        out
    })
}

/// The `N`-square chroma block at `at` of a macroblock, from `lists` by the vectors `mv`.
fn chroma_part<const N: usize>(
    [past, ahead]: &[Search<'_>; 2],
    plane: usize,
    at: (usize, usize),
    lists: Lists,
    mv: [Vector; 2],
) -> [[u8; N]; N] {
    let one = |search: &Search<'_>, mv| {
        let place = (search.x / 2 + at.0, search.y / 2 + at.1);
        chroma(search.window, plane, place, mv)
    };
    match lists {
        BOTH => mean(one(past, mv[0]), &one(ahead, mv[1])),
        PAST => one(past, mv[0]),
        _ => one(ahead, mv[1]),
    }
}
