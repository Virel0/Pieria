//! The extra search process (7.10.2.12 and 7.10.2.13): when fewer than two candidates were
//! found, vectors of neighbours that use other reference frames, then the global vectors.

use super::MvStack;
use crate::block::Block;
use crate::consts::{bh4, bw4, refs};
use crate::ec::Symbols;
use crate::frame::Mv;
use crate::tile::Tile;
use crate::util::{at, put};

/// `RefIdMvs` and `RefDiffMvs` with their counts, for each list.
#[derive(Default)]
struct Found {
    same: [[Mv; 2]; 2],
    same_count: [usize; 2],
    other: [[Mv; 2]; 2],
    other_count: [usize; 2],
}

impl<S: Symbols> Tile<'_, S> {
    /// The add extra mv candidate process for the neighbour at (`row`, `col`).
    fn add_extra_mv(&self, b: &Block, st: &mut MvStack, found: &mut Found, row: usize, col: usize) {
        let cand = self.mi(row, col);
        let bias = |reference: i8| at(&self.f.hdr.ref_frame_sign_bias, reference.max(0) as usize);
        let compound = b.ref_frame[1] > refs::INTRA;
        for cand_list in 0..2 {
            let cand_ref = at(&cand.ref_frame, cand_list);
            if cand_ref <= refs::INTRA {
                continue;
            }
            let cand_mv = at(&cand.mv, cand_list);
            let flipped = cand_mv.map(|c| c.saturating_neg());
            if !compound {
                let mv = if bias(cand_ref) != bias(b.ref_frame[0]) {
                    flipped
                } else {
                    cand_mv
                };
                let known = st.mvs.iter().take(st.found).any(|have| have[0] == mv);
                if !known {
                    put(&mut st.mvs, st.found, [mv, [0; 2]]);
                    put(&mut st.weights, st.found, 2);
                    st.found += 1;
                }
                continue;
            }
            for list in 0..2 {
                let reference = at(&b.ref_frame, list);
                let (Some(same), Some(other)) = (
                    found.same_count.get_mut(list),
                    found.other_count.get_mut(list),
                ) else {
                    continue;
                };
                if cand_ref == reference && *same < 2 {
                    if let Some(mvs) = found.same.get_mut(list) {
                        put(mvs, *same, cand_mv);
                    }
                    *same += 1;
                } else if *other < 2 {
                    let mv = if bias(cand_ref) != bias(reference) {
                        flipped
                    } else {
                        cand_mv
                    };
                    if let Some(mvs) = found.other.get_mut(list) {
                        put(mvs, *other, mv);
                    }
                    *other += 1;
                }
            }
        }
    }

    /// The extra search process.
    pub(super) fn extra_search(&self, b: &Block, st: &mut MvStack) {
        let mut found = Found::default();
        let w4 = b.w4.min(16).min(self.f.mi_cols - b.col);
        let h4 = b.h4.min(16).min(self.f.mi_rows - b.row);
        let num4 = w4.min(h4);
        for pass in 0..2 {
            let mut i = 0;
            while i < num4 && st.found < 2 {
                let (row, col) = if pass == 0 {
                    (b.row as i64 - 1, (b.col + i) as i64)
                } else {
                    ((b.row + i) as i64, b.col as i64 - 1)
                };
                if !self.is_inside(row, col) {
                    break;
                }
                let (row, col) = (row as usize, col as usize);
                self.add_extra_mv(b, st, &mut found, row, col);
                let size = usize::from(self.mi(row, col).size);
                i += if pass == 0 { bw4(size) } else { bh4(size) }.max(1);
            }
        }
        if b.ref_frame[1] <= refs::INTRA {
            for i in st.found..2 {
                put(&mut st.mvs, i, [st.global[0], [0; 2]]);
            }
            return;
        }
        let mut combined = [[[0i16; 2]; 2]; 2];
        for list in 0..2 {
            let same = at(&found.same, list);
            let other = at(&found.other, list);
            let candidates = same
                .iter()
                .take(at(&found.same_count, list))
                .chain(other.iter().take(at(&found.other_count, list)))
                .copied()
                .chain(std::iter::repeat(at(&st.global, list)));
            for (pair, mv) in combined.iter_mut().zip(candidates) {
                put(pair, list, mv);
            }
        }
        if st.found == 1 {
            let pick = if combined[0] == st.mvs[0] {
                combined[1]
            } else {
                combined[0]
            };
            put(&mut st.mvs, 1, pick);
            put(&mut st.weights, 1, 2);
            st.found = 2;
        } else {
            for pair in combined {
                put(&mut st.mvs, st.found, pair);
                put(&mut st.weights, st.found, 2);
                st.found += 1;
            }
        }
    }
}
