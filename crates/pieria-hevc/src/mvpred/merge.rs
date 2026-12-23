//! Merge mode (ITU-T H.265, 8.5.3.2.2 to 8.5.3.2.5): the candidates a merged prediction block
//! picks its motion from: its neighbours', the collocated picture's, pairs of those combined,
//! and zero vectors.

use super::Block;
use crate::picture::Motion;
use crate::slice::SliceDecoder;
use crate::slice::cu::Part;
use crate::tools::Tool;

/// `l0CandIdx` and `l1CandIdx` by `combIdx` (table 8-7).
const COMBINATIONS: [[usize; 2]; 12] = [
    [0, 1],
    [1, 0],
    [0, 2],
    [2, 0],
    [1, 2],
    [2, 1],
    [0, 3],
    [3, 0],
    [1, 3],
    [3, 1],
    [2, 3],
    [3, 2],
];

/// The merging candidates, at most five.
#[derive(Debug, Default)]
struct Candidates {
    list: [Motion; 5],
    len: usize,
}

impl Candidates {
    fn push(&mut self, m: Motion) {
        if let Some(e) = self.list.get_mut(self.len) {
            *e = m;
            self.len += 1;
        }
    }
}

impl SliceDecoder<'_> {
    /// The motion of the merged prediction block `b`, candidate `merge_idx` (8.5.3.2.2).
    pub(crate) fn merge_motion(&mut self, b: &Block, merge_idx: usize) -> Motion {
        let small = b.w + b.h == 12;
        if self.p.merge_level > 2 {
            self.tools.hit(Tool::MergeParallel);
        }
        // Under a parallel merge level, an 8x8 coding block's blocks share its candidates.
        let shared = Block {
            x: b.cb[0],
            y: b.cb[1],
            w: b.cb_size,
            h: b.cb_size,
            part_idx: 0,
            part: Part::Whole,
            ..*b
        };
        let b = if self.p.merge_level > 2 && b.cb_size == 8 {
            &shared
        } else {
            b
        };
        let mut c = Candidates::default();
        self.spatial(b, &mut c);
        let original = self.merge_temporal(b, &mut c);
        if self.p.b_slice && original > 1 && original < self.p.max_merge {
            self.combined(&mut c, original);
        }
        let mut zero = 0;
        let references = if self.p.b_slice {
            self.refs.lists[0].len().min(self.refs.lists[1].len())
        } else {
            self.refs.lists[0].len()
        };
        while c.len < self.p.max_merge.min(5) {
            let idx = if zero < references { zero as i8 } else { 0 };
            c.push(Motion {
                mv: [[0; 2]; 2],
                ref_idx: [idx, if self.p.b_slice { idx } else { -1 }],
            });
            zero += 1;
            if c.len == merge_idx + 1 {
                self.tools.hit(Tool::MergeZero);
            }
        }
        let mut m = c.list.get(merge_idx).copied().unwrap_or_default();
        if small && m.uses(0) && m.uses(1) {
            m.ref_idx[1] = -1;
            m.mv[1] = [0; 2];
        }
        m
    }

    /// The candidates from neighbouring blocks (8.5.3.2.3), in the order A1, B1, B0, A0, B2.
    fn spatial(&mut self, b: &Block, c: &mut Candidates) {
        let level = self.p.merge_level;
        let (x, y, w, h) = (b.x as i32, b.y as i32, b.w as i32, b.h as i32);
        let get = |d: &Self, xn: i32, yn: i32| {
            let together = x >> level == xn >> level && y >> level == yn >> level;
            if together {
                None
            } else {
                d.neighbour(b, xn, yn)
            }
        };
        let second = b.part_idx == 1;
        let a1 = get(self, x - 1, y + h - 1)
            .filter(|_| !(second && matches!(b.part, Part::Columns | Part::Left | Part::Right)));
        let b1 = get(self, x + w - 1, y - 1)
            .filter(|_| !(second && matches!(b.part, Part::Rows | Part::Top | Part::Bottom)));
        let b0 = get(self, x + w, y - 1);
        let a0 = get(self, x - 1, y + h);
        let b2 = get(self, x - 1, y - 1);
        let differs = |n: Option<Motion>, from: Option<Motion>| from.is_none() || n != from;
        let mut take = |m: Option<Motion>, keep: bool| {
            if let Some(m) = m.filter(|_| keep) {
                c.push(m);
            }
        };
        take(a1, true);
        take(b1, differs(b1, a1));
        take(b0, differs(b0, b1));
        take(a0, differs(a0, a1));
        // B2 only makes a fifth candidate when one of the four before it was left out.
        let four = c.len == 4;
        if !four
            && differs(b2, a1)
            && differs(b2, b1)
            && let Some(m) = b2
        {
            c.push(m);
        }
    }

    /// Adds the temporal candidate, if there is one; gives `numOrigMergeCand`.
    fn merge_temporal(&mut self, b: &Block, c: &mut Candidates) -> usize {
        let at = [b.x, b.y, b.w, b.h];
        let l0 = self.temporal(at, 0, 0);
        let l1 = if self.p.b_slice {
            self.temporal(at, 1, 0)
        } else {
            None
        };
        if l0.is_some() || l1.is_some() {
            self.tools.hit(Tool::MergeTemporal);
            c.push(Motion {
                mv: [l0.unwrap_or_default(), l1.unwrap_or_default()],
                ref_idx: [
                    if l0.is_some() { 0 } else { -1 },
                    if l1.is_some() { 0 } else { -1 },
                ],
            });
        }
        c.len
    }

    /// Adds combined bi-predictive candidates (8.5.3.2.4): list 0 of one candidate with list
    /// 1 of another, where the two don't predict the same.
    fn combined(&mut self, c: &mut Candidates, original: usize) {
        for &[i0, i1] in COMBINATIONS.iter().take(original * (original - 1)) {
            if c.len >= self.p.max_merge {
                break;
            }
            let (Some(l0), Some(l1)) = (c.list.get(i0).copied(), c.list.get(i1).copied()) else {
                continue;
            };
            if !l0.uses(0) || !l1.uses(1) {
                continue;
            }
            let ((mv0, r0), (mv1, r1)) = (l0.of(0), l1.of(1));
            if self.refs.entry(0, r0).poc != self.refs.entry(1, r1).poc || mv0 != mv1 {
                self.tools.hit(Tool::MergeCombined);
                c.push(Motion {
                    mv: [mv0, mv1],
                    ref_idx: [r0 as i8, r1 as i8],
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
