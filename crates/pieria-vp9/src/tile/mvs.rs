//! Motion vector prediction (6.5) and a block's motion vectors (6.4.18 to 6.4.20).

use super::Tile;
use super::modes::{NEARESTMV, NEARMV, NEWMV};
use crate::boolean::{Bits, What};
use crate::grid::{Mi, Moved, Mv, SubMvs};
use crate::tables::sizes as t;
use crate::trees;
use crate::util::{at, bump, bump_at, clip3, pair, row};

/// `MV_BORDER`, and `(BORDERINPIXELS - INTERP_EXTEND) << 3`.
const MV_BORDER: i32 = 128;
const BEST_BORDER: i32 = (160 - 4) << 3;
/// `COMPANDED_MVREF_THRESH`.
const COMPANDED_MVREF_THRESH: u16 = 8;

/// `use_mv_hp( deltaMv )` (6.5.13).
fn use_mv_hp(mv: Mv) -> bool {
    mv.iter()
        .all(|c| (c.unsigned_abs() >> 3) < COMPANDED_MVREF_THRESH)
}

/// The candidates found so far: `RefListMv` and `RefMvCount`, up to the `wanted` first of them.
#[derive(Debug)]
struct List {
    mv: [Mv; 2],
    count: usize,
    wanted: usize,
}

impl List {
    /// Whether no candidate that follows changes what is wanted.
    fn full(&self) -> bool {
        self.count >= self.wanted
    }

    /// `add_mv_ref_list( refList )` (6.5.6) for the candidate `mv`.
    fn add(&mut self, mv: Mv) {
        if self.count >= 2 || (self.count > 0 && mv == self.mv[0]) {
            return;
        }
        if let Some(slot) = self.mv.get_mut(self.count) {
            *slot = mv;
        }
        self.count += 1;
    }

    /// `if_same_ref_frame_add_mv` (6.5.7) for the block `cand`.
    fn add_same(&mut self, cand: Moved, ref_frame: i8) {
        for (&frame, &mv) in cand.ref_frame.iter().zip(&cand.mv) {
            if frame == ref_frame {
                self.add(mv);
                return;
            }
        }
    }

    /// `if_diff_ref_frame_add_mv` (6.5.8) for the block `cand`, with `scale_mv` (6.5.9).
    fn add_diff(&mut self, cand: Moved, ref_frame: i8, bias: &[bool; 4]) {
        let [mv0, mv1] = cand.mv;
        let scaled = |mv: Mv, frame: i8| {
            if at(bias, frame.max(0) as usize) != at(bias, ref_frame.max(0) as usize) {
                [mv[0].saturating_neg(), mv[1].saturating_neg()]
            } else {
                mv
            }
        };
        let [frame0, frame1] = cand.ref_frame;
        if frame0 > 0 && frame0 != ref_frame {
            self.add(scaled(mv0, frame0));
        }
        if frame1 > 0 && frame1 != ref_frame && mv0 != mv1 {
            self.add(scaled(mv1, frame1));
        }
    }
}

impl<D: Bits> Tile<'_, D> {
    /// The block at `offset` (rows, columns) from the one being read, where `is_inside`
    /// (6.5.2).
    fn candidate(&self, offset: [i8; 2]) -> Option<&Mi> {
        self.candidate_at(offset).map(|(cand, _)| cand)
    }

    /// [`Tile::candidate`], and where it is.
    fn candidate_at(&self, offset: [i8; 2]) -> Option<(&Mi, [usize; 2])> {
        let r = self.b.row.checked_add_signed(isize::from(offset[0]))?;
        let c = self.b.col.checked_add_signed(isize::from(offset[1]))?;
        if r >= self.f.mi_rows {
            return None;
        }
        Some((self.cells.get(r, c)?, [r, c]))
    }

    /// `clamp_mv_row` and `clamp_mv_col` (6.5.4, 6.5.5) with the same `border`.
    fn clamp_mv(&self, mv: Mv, border: i32) -> Mv {
        let (f, b) = (self.f, &self.b);
        let edges = |at: usize, len: usize, all: usize| {
            let to_start = -((at * 64) as i32);
            let to_end = (all as i32 - len as i32 - at as i32) * 64;
            (to_start - border, to_end + border)
        };
        let (top, bottom) = edges(b.row, b.h8, f.mi_rows);
        let (left, right) = edges(b.col, b.w8, f.mi_cols);
        [
            clip3(top, bottom, i32::from(mv[0])) as i16,
            clip3(left, right, i32::from(mv[1])) as i16,
        ]
    }

    /// `ModeContext` for the block (6.5.1), which the first two blocks beside it give, whatever
    /// the reference frame.
    pub(super) fn find_mode_context(&mut self) {
        let search = row(&t::MV_REF_BLOCKS, self.b.size);
        let beside = search.iter().take(2).filter_map(|&at| self.candidate(at));
        let counter: usize = beside
            .map(|cand| usize::from(at(&t::MODE_2_COUNTER, usize::from(cand.y_mode))))
            .sum();
        self.b.mode_context = at(&t::COUNTER_TO_CONTEXT, counter).min(6);
    }

    /// `find_mv_refs( refFrame, block )` (6.5.1) but for `ModeContext`: the first `wanted`, 1 or
    /// 2, of `RefListMv`.
    pub(super) fn find_mv_refs(
        &self,
        ref_frame: i8,
        block: Option<usize>,
        wanted: usize,
    ) -> [Mv; 2] {
        let mut list = List {
            mv: [[0; 2]; 2],
            count: 0,
            wanted,
        };
        self.find(ref_frame, block, &mut list);
        list.mv.map(|mv| self.clamp_mv(mv, MV_BORDER))
    }

    /// Adds the candidates for `ref_frame` to `list` until it is full.
    fn find(&self, ref_frame: i8, block: Option<usize>, list: &mut List) {
        let f = self.f;
        let search = row(&t::MV_REF_BLOCKS, self.b.size);
        for &offset in search.iter().take(2) {
            let Some((cand, [r, c])) = self.candidate_at(offset) else {
                continue;
            };
            let mvs = block.map_or(cand.mv, |block| {
                let column = row(&t::IDX_N_COLUMN_TO_SUBBLOCK, block);
                let sub = usize::from(pair(column, usize::from(offset[1] == 0)));
                row_mv(&self.cells.sub_mvs(r, c, cand), sub)
            });
            for (&frame, &mv) in cand.ref_frame.iter().zip(&mvs) {
                if frame == ref_frame {
                    list.add(mv);
                    break;
                }
            }
            if list.full() {
                return;
            }
        }
        for &offset in search.iter().skip(2) {
            if let Some(cand) = self.candidate(offset) {
                list.add_same(cand.moved(), ref_frame);
                if list.full() {
                    return;
                }
            }
        }
        let prev = f.prev.and_then(|prev| prev.get(self.b.row, self.b.col));
        if let Some(prev) = prev {
            list.add_same(prev, ref_frame);
            if list.full() {
                return;
            }
        }
        let bias = &f.hdr.ref_frame_sign_bias;
        for &offset in search {
            if let Some(cand) = self.candidate(offset) {
                list.add_diff(cand.moved(), ref_frame, bias);
                if list.full() {
                    return;
                }
            }
        }
        if let Some(prev) = prev {
            list.add_diff(prev, ref_frame, bias);
        }
    }

    /// `find_best_ref_mvs( refList )` (6.5.12) from the candidates `list`.
    pub(super) fn find_best_ref_mvs(&mut self, ref_list: usize, list: [Mv; 2]) {
        let high = self.f.hdr.allow_high_precision_mv;
        let best = list.map(|mv| {
            let mut mv = mv;
            if !high || !use_mv_hp(mv) {
                for c in &mut mv {
                    if *c & 1 != 0 {
                        *c += if *c > 0 { -1 } else { 1 };
                    }
                }
            }
            self.clamp_mv(mv, BEST_BORDER)
        });
        if let Some(nearest) = self.b.nearest.get_mut(ref_list) {
            *nearest = best[0];
        }
        if let Some(near) = self.b.near.get_mut(ref_list) {
            *near = best[1];
        }
        if let Some(slot) = self.b.best.get_mut(ref_list) {
            *slot = best[0];
        }
    }

    /// `append_sub8x8_mvs( block, refList )` (6.5.14).
    pub(super) fn append_sub8x8_mvs(&mut self, block: usize, ref_list: usize) {
        let ref_frame = at(&self.b.mi.ref_frame, ref_list);
        let list = self.find_mv_refs(ref_frame, Some(block), 2);
        let done = |b: usize| pair(&row_mv(&self.b.sub_mvs, b), ref_list);
        // `sub8x8Mvs`: the candidates that differ from the first, then zero.
        let mut found = Found::default();
        match block {
            0 => {
                // Both of `RefListMv`, alike or not.
                found.mv = [list[0], list[1]];
                found.n = 2;
            }
            1 | 2 => found.push(done(0)),
            _ => {
                found.push(done(2));
                found.push(done(1));
                found.push(done(0));
            }
        }
        if block != 0 {
            found.push(list[0]);
            found.push(list[1]);
        }
        let out = found.mv;
        if let Some(nearest) = self.b.nearest.get_mut(ref_list) {
            *nearest = out[0];
        }
        if let Some(near) = self.b.near.get_mut(ref_list) {
            *near = out[1];
        }
    }

    /// `assign_mv( isCompound )` (6.4.18): `Mv`.
    pub(super) fn assign_mv(&mut self, compound: bool) -> [Mv; 2] {
        let mut mv = [[0i16; 2]; 2];
        for (i, mv) in mv.iter_mut().enumerate().take(1 + usize::from(compound)) {
            *mv = match self.b.mi.y_mode {
                NEWMV => self.read_mv(i),
                NEARESTMV => pair(&self.b.nearest, i),
                NEARMV => pair(&self.b.near, i),
                _ => [0; 2],
            };
        }
        mv
    }

    /// `read_mv( ref )` (6.4.19).
    fn read_mv(&mut self, ref_list: usize) -> Mv {
        let best = pair(&self.b.best, ref_list);
        let use_hp = self.f.hdr.allow_high_precision_mv && use_mv_hp(best);
        self.d.about(What::Mv);
        let joint = self.d.tree(&trees::MV_JOINT, &self.f.probs.mv_joint);
        bump(&mut self.counts.mv_joint, usize::from(joint));
        let mut diff = [0i32; 2];
        if joint & 2 != 0 {
            diff[0] = self.read_mv_component(0, use_hp);
        }
        if joint & 1 != 0 {
            diff[1] = self.read_mv_component(1, use_hp);
        }
        self.d.about(What::Other);
        [0, 1].map(|c: usize| {
            let sum = i32::from(pair(&best, c)) + pair(&diff, c);
            sum.clamp(i32::from(i16::MIN) + 1, i32::from(i16::MAX)) as i16
        })
    }

    /// `read_mv_component( comp )` (6.4.20). A bit that isn't read for want of high
    /// precision is 1, and is counted as any other (9.3.4).
    fn read_mv_component(&mut self, comp: usize, use_hp: bool) -> i32 {
        let p = pair(&self.f.probs.mv, comp);
        let Some(c) = self.counts.mv.get_mut(comp) else {
            return 0;
        };
        let sign = self.d.read(p.sign);
        bump(&mut c.sign, usize::from(sign));
        let class = usize::from(self.d.tree(&trees::MV_CLASS, &p.class));
        bump(&mut c.class, class);
        let mag = if class == 0 {
            let bit = usize::from(self.d.read(p.class0_bit));
            bump(&mut c.class0_bit, bit);
            let fr = self.d.tree(&trees::MV_FR, row(&p.class0_fr, bit));
            bump_at(&mut c.class0_fr, bit, usize::from(fr));
            let hp = !use_hp || self.d.read(p.class0_hp);
            bump(&mut c.class0_hp, usize::from(hp));
            ((bit as i32) << 3 | i32::from(fr) << 1 | i32::from(hp)) + 1
        } else {
            let mut d = 0i32;
            for i in 0..class {
                let bit = self.d.read(at(&p.bits, i));
                bump_at(&mut c.bits, i, usize::from(bit));
                d |= i32::from(bit) << i;
            }
            let fr = self.d.tree(&trees::MV_FR, &p.fr);
            bump(&mut c.fr, usize::from(fr));
            let hp = !use_hp || self.d.read(p.hp);
            bump(&mut c.hp, usize::from(hp));
            (2 << (class + 2)) + ((d << 3 | i32::from(fr) << 1 | i32::from(hp)) + 1)
        };
        if sign { -mag } else { mag }
    }
}

/// `sub8x8Mvs` (6.5.14): the first candidate, and the first after it that differs.
#[derive(Debug, Default)]
struct Found {
    mv: [Mv; 2],
    n: usize,
}

impl Found {
    fn push(&mut self, mv: Mv) {
        if self.n == 0 {
            self.mv[0] = mv;
            self.n = 1;
        } else if self.n == 1 && mv != self.mv[0] {
            self.mv[1] = mv;
            self.n = 2;
        }
    }
}

/// The motion vectors of 4x4 block `b` of a block.
fn row_mv(mv: &SubMvs, b: usize) -> [Mv; 2] {
    mv.get(b).copied().unwrap_or_default()
}
