//! Macroblock types and their binarizations (ITU-T H.264, tables 7-11 to 7-18 and 9-36 to 9-38).

use super::Coder;
use crate::mb::{AHEAD, BOTH, Kind, Lists, Mb, PAST, Split};
use crate::params::Role;

impl Coder {
    /// `mb_type` (tables 9-36 to 9-39), with the four `sub_mb_type`s of P_8x8 or B_8x8.
    pub(super) fn kind(&mut self, mb: &Mb) {
        if mb.kind.intra() {
            return self.intra_kind(mb);
        }
        if self.b() {
            return self.b_kind(mb);
        }
        // ctxIdx 14 says intra, then 15 to 17.
        let bins = match mb.kind {
            Kind::Inter(Split::Quarters) => [false, true],
            Kind::Inter(Split::Columns) => [true, false],
            Kind::Inter(Split::Rows) => [true, true],
            _ => [false, false],
        };
        let [first, second] = bins;
        let c = &mut self.cabac;
        c.decision(14, false);
        c.decision(15, first);
        c.decision(if first { 17 } else { 16 }, second);
        if bins == [false, true] {
            for _ in 0..4 {
                c.decision(21, true);
            }
        }
    }

    /// A B slice's inter `mb_type` (tables 7-14 and 9-37), with B_8x8's `sub_mb_type`s.
    fn b_kind(&mut self, mb: &Mb) {
        let inc = self.count(|b| !b.direct);
        let c = &mut self.cabac;
        c.decision(27 + inc, mb.kind != Kind::Direct);
        let Kind::Inter(split) = mb.kind else {
            return;
        };
        let [first, ..] = mb.lists;
        if split == Split::Whole && first != BOTH {
            c.decision(27 + 3, false);
            return c.decision(27 + 5, first == AHEAD);
        }
        // After two ones, the bins of `mb_type`: four, or five from 12 on but for 22.
        let (code, bins) = match split {
            Split::Whole => (0b0000, 4),
            Split::Quarters => (0b1111, 4),
            _ => match b_split(split, &mb.lists) {
                number @ 0..=10 => (u32::from(number) - 3, 4),
                11 => (0b1110, 4),
                number => (0b10000 | (u32::from(number) - 12), 5),
            },
        };
        c.decision(27 + 3, true);
        for bit in (0..bins).rev() {
            // The third bin follows a one, so it takes the fourth context (9.3.3.1.2).
            let ctx = if bit + 1 == bins { 4 } else { 5 };
            c.decision(27 + ctx, code >> bit & 1 == 1);
        }
        if split == Split::Quarters {
            for (b, &lists) in mb.lists.iter().enumerate() {
                let lists = if mb.direct >> b & 1 == 1 { 0 } else { lists };
                self.sub_kind(lists);
            }
        }
    }

    /// A B slice's `sub_mb_type` (table 9-38) of a whole 8x8 block predicted from `lists`, or
    /// of a direct one if they are none.
    fn sub_kind(&mut self, lists: Lists) {
        let c = &mut self.cabac;
        c.decision(36, lists != 0);
        match lists {
            0 => {}
            BOTH => {
                c.decision(37, true);
                c.decision(38, false);
                c.decision(39, false);
                c.decision(39, false);
            }
            _ => {
                c.decision(37, false);
                c.decision(39, lists == AHEAD);
            }
        }
    }

    /// An intra `mb_type`, after a prefix in P slices.
    fn intra_kind(&mut self, mb: &Mb) {
        let nxn = mb.kind == Kind::INxN;
        // The contexts of its bins: whether it isn't I_NxN, luma's pattern, chroma's two, and
        // the mode's two.
        let [first, luma, chroma, chroma2, mode, mode2] = match self.role {
            Role::Key => {
                let inc = self.count(|b| b.not_nxn);
                [3 + inc, 6, 7, 8, 9, 10]
            }
            Role::P => {
                self.cabac.decision(14, true);
                [17, 18, 19, 19, 20, 20]
            }
            Role::B { .. } => {
                // The bins 111101 (table 9-37).
                let inc = self.count(|b| !b.direct);
                let c = &mut self.cabac;
                c.decision(27 + inc, true);
                c.decision(27 + 3, true);
                c.decision(27 + 4, true);
                for bin in [true, false, true] {
                    c.decision(27 + 5, bin);
                }
                [32, 33, 34, 34, 35, 35]
            }
        };
        let c = &mut self.cabac;
        c.decision(first, !nxn);
        if nxn {
            return;
        }
        c.terminate(mb.kind == Kind::IPcm);
        if mb.kind == Kind::IPcm {
            return;
        }
        c.decision(luma, mb.cbp & 15 != 0);
        c.decision(chroma, mb.cbp >> 4 != 0);
        if mb.cbp >> 4 != 0 {
            c.decision(chroma2, mb.cbp >> 4 == 2);
        }
        c.decision(mode, mb.mode_16x16 & 2 != 0);
        c.decision(mode2, mb.mode_16x16 & 1 != 0);
    }
}

/// The number of a B type of two partitions (table 7-14), 4 to 21, by the lists of each.
fn b_split(split: Split, &[first, second, third, _]: &[Lists; 4]) -> u8 {
    let last = if split == Split::Rows { third } else { second };
    let pair = match (first, last) {
        (PAST, PAST) => 0,
        (AHEAD, AHEAD) => 1,
        (PAST, AHEAD) => 2,
        (AHEAD, PAST) => 3,
        (PAST, _) => 4,
        (AHEAD, _) => 5,
        (_, PAST) => 6,
        (_, AHEAD) => 7,
        _ => 8,
    };
    4 + 2 * pair + u8::from(split == Split::Columns)
}
