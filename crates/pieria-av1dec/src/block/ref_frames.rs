//! A block's reference frames (5.11.25) and the contexts they are read with (8.3.2).

use super::Block;
use crate::cdf;
use crate::consts::{refs, seg};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::tools::Tool;

/// `ref_count_ctx( counts0, counts1 )`.
fn count_ctx(a: usize, b: usize) -> usize {
    match a.cmp(&b) {
        std::cmp::Ordering::Less => 0,
        std::cmp::Ordering::Equal => 1,
        std::cmp::Ordering::Greater => 2,
    }
}

/// `check_backward( refFrame )`.
fn backward(reference: i8) -> bool {
    (refs::BWDREF..=refs::ALTREF).contains(&reference)
}

impl Block {
    /// `count_refs( frameType )` summed over `frames`: how many of the reference frames of
    /// the blocks above and left are among them.
    fn count(&self, frames: &[i8]) -> usize {
        let mut c = 0;
        if self.avail_u {
            c += self.above_ref.iter().filter(|r| frames.contains(r)).count();
        }
        if self.avail_l {
            c += self.left_ref.iter().filter(|r| frames.contains(r)).count();
        }
        c
    }

    /// The context of `comp_ref` and of `single_ref_p3`.
    fn ctx_last12_last3gold(&self) -> usize {
        count_ctx(
            self.count(&[refs::LAST, refs::LAST2]),
            self.count(&[refs::LAST3, refs::GOLDEN]),
        )
    }

    /// The context of `comp_ref_p1` and of `single_ref_p4`.
    fn ctx_last_last2(&self) -> usize {
        count_ctx(self.count(&[refs::LAST]), self.count(&[refs::LAST2]))
    }

    /// The context of `comp_ref_p2`, `single_ref_p5` and `uni_comp_ref_p2`.
    fn ctx_last3_gold(&self) -> usize {
        count_ctx(self.count(&[refs::LAST3]), self.count(&[refs::GOLDEN]))
    }

    /// The context of `comp_bwdref` and of `single_ref_p2`.
    fn ctx_bwd_alt(&self) -> usize {
        count_ctx(
            self.count(&[refs::BWDREF, refs::ALTREF2]),
            self.count(&[refs::ALTREF]),
        )
    }

    /// The context of `comp_bwdref_p1` and of `single_ref_p6`.
    fn ctx_bwd_alt2(&self) -> usize {
        count_ctx(self.count(&[refs::BWDREF]), self.count(&[refs::ALTREF2]))
    }

    /// The context of `single_ref_p1` and of `uni_comp_ref`.
    fn ctx_forward_backward(&self) -> usize {
        let forward = [refs::LAST, refs::LAST2, refs::LAST3, refs::GOLDEN];
        let back = [refs::BWDREF, refs::ALTREF2, refs::ALTREF];
        count_ctx(self.count(&forward), self.count(&back))
    }

    /// Whether the block above, or left, is intra, and whether it has one reference frame.
    pub(crate) fn above_intra(&self) -> bool {
        self.above_ref[0] <= refs::INTRA
    }
    pub(crate) fn left_intra(&self) -> bool {
        self.left_ref[0] <= refs::INTRA
    }
    pub(crate) fn above_single(&self) -> bool {
        self.above_ref[1] <= refs::INTRA
    }
    pub(crate) fn left_single(&self) -> bool {
        self.left_ref[1] <= refs::INTRA
    }

    /// The context of `comp_mode`.
    fn comp_mode_ctx(&self) -> usize {
        let (above, left) = (self.above_ref[0], self.left_ref[0]);
        match (self.avail_u, self.avail_l) {
            (true, true) => match (self.above_single(), self.left_single()) {
                (true, true) => usize::from(backward(above) ^ backward(left)),
                (true, false) => 2 + usize::from(backward(above) || self.above_intra()),
                (false, true) => 2 + usize::from(backward(left) || self.left_intra()),
                (false, false) => 4,
            },
            (true, false) if self.above_single() => usize::from(backward(above)),
            (false, true) if self.left_single() => usize::from(backward(left)),
            (false, false) => 1,
            _ => 3,
        }
    }

    /// The context of `comp_ref_type`.
    fn comp_ref_type_ctx(&self) -> usize {
        let same_dir = |a: i8, b: i8| (a >= refs::BWDREF) == (b >= refs::BWDREF);
        let (above0, above1) = (self.above_ref[0], self.above_ref[1]);
        let (left0, left1) = (self.left_ref[0], self.left_ref[1]);
        let above_comp = self.avail_u && !self.above_intra() && !self.above_single();
        let left_comp = self.avail_l && !self.left_intra() && !self.left_single();
        let above_uni = above_comp && same_dir(above0, above1);
        let left_uni = left_comp && same_dir(left0, left1);
        if self.avail_u && !self.above_intra() && self.avail_l && !self.left_intra() {
            let samedir = usize::from(same_dir(above0, left0));
            match (above_comp, left_comp) {
                (false, false) => 1 + 2 * samedir,
                (false, true) => {
                    if left_uni {
                        3 + samedir
                    } else {
                        1
                    }
                }
                (true, false) => {
                    if above_uni {
                        3 + samedir
                    } else {
                        1
                    }
                }
                (true, true) => match (above_uni, left_uni) {
                    (false, false) => 0,
                    (true, true) => {
                        3 + usize::from((above0 == refs::BWDREF) == (left0 == refs::BWDREF))
                    }
                    _ => 2,
                },
            }
        } else if self.avail_u && self.avail_l {
            if above_comp {
                1 + 2 * usize::from(above_uni)
            } else if left_comp {
                1 + 2 * usize::from(left_uni)
            } else {
                2
            }
        } else if above_comp {
            4 * usize::from(above_uni)
        } else if left_comp {
            4 * usize::from(left_uni)
        } else {
            2
        }
    }
}

impl<S: Symbols> Tile<'_, S> {
    /// One of the binary choices of the reference frame syntax, read with CDF `index` of
    /// `table`.
    fn bit(&mut self, table: cdf::Table, index: usize) -> bool {
        self.read(table, index) == 1
    }

    /// The two reference frames of a compound block.
    fn read_compound_refs(&mut self, b: &Block) -> [i8; 2] {
        if self.bit(cdf::COMP_REF_TYPE, b.comp_ref_type_ctx()) {
            // BIDIR_COMP_REFERENCE: one frame before, one after.
            self.to.tools.hit(Tool::CompoundBidir);
            let first = if !self.bit(cdf::COMP_REF, b.ctx_last12_last3gold() * 3) {
                if self.bit(cdf::COMP_REF, b.ctx_last_last2() * 3 + 1) {
                    refs::LAST2
                } else {
                    refs::LAST
                }
            } else if self.bit(cdf::COMP_REF, b.ctx_last3_gold() * 3 + 2) {
                refs::GOLDEN
            } else {
                refs::LAST3
            };
            let second = if self.bit(cdf::COMP_BWD_REF, b.ctx_bwd_alt() * 2) {
                refs::ALTREF
            } else if self.bit(cdf::COMP_BWD_REF, b.ctx_bwd_alt2() * 2 + 1) {
                refs::ALTREF2
            } else {
                refs::BWDREF
            };
            return [first, second];
        }
        self.to.tools.hit(Tool::CompoundUnidir);
        if self.bit(cdf::UNI_COMP_REF, b.ctx_forward_backward() * 3) {
            return [refs::BWDREF, refs::ALTREF];
        }
        let last2_ctx = count_ctx(
            b.count(&[refs::LAST2]),
            b.count(&[refs::LAST3, refs::GOLDEN]),
        );
        if !self.bit(cdf::UNI_COMP_REF, last2_ctx * 3 + 1) {
            return [refs::LAST, refs::LAST2];
        }
        if self.bit(cdf::UNI_COMP_REF, b.ctx_last3_gold() * 3 + 2) {
            [refs::LAST, refs::GOLDEN]
        } else {
            [refs::LAST, refs::LAST3]
        }
    }

    /// The reference frame of a block with one.
    fn read_single_ref(&mut self, b: &Block) -> i8 {
        if self.bit(cdf::SINGLE_REF, b.ctx_forward_backward() * 6) {
            if self.bit(cdf::SINGLE_REF, b.ctx_bwd_alt() * 6 + 1) {
                refs::ALTREF
            } else if self.bit(cdf::SINGLE_REF, b.ctx_bwd_alt2() * 6 + 5) {
                refs::ALTREF2
            } else {
                refs::BWDREF
            }
        } else if self.bit(cdf::SINGLE_REF, b.ctx_last12_last3gold() * 6 + 2) {
            if self.bit(cdf::SINGLE_REF, b.ctx_last3_gold() * 6 + 4) {
                refs::GOLDEN
            } else {
                refs::LAST3
            }
        } else if self.bit(cdf::SINGLE_REF, b.ctx_last_last2() * 6 + 3) {
            refs::LAST2
        } else {
            refs::LAST
        }
    }

    /// `read_ref_frames( )`.
    pub(crate) fn read_ref_frames(&mut self, b: &mut Block) {
        let hdr = self.f.hdr;
        b.ref_frame = if b.skip_mode {
            [hdr.skip_mode_frame[0] as i8, hdr.skip_mode_frame[1] as i8]
        } else if self.f.seg_feature(b.segment_id, seg::REF_FRAME) {
            [
                self.f.seg_data(b.segment_id, seg::REF_FRAME) as i8,
                refs::NONE,
            ]
        } else if self.f.seg_feature(b.segment_id, seg::SKIP)
            || self.f.seg_feature(b.segment_id, seg::GLOBALMV)
        {
            [refs::LAST, refs::NONE]
        } else {
            let compound = hdr.reference_select
                && b.w4.min(b.h4) >= 2
                && self.bit(cdf::COMP_MODE, b.comp_mode_ctx());
            if compound {
                self.read_compound_refs(b)
            } else {
                [self.read_single_ref(b), refs::NONE]
            }
        };
    }
}
