//! Prediction units (ITU-T H.265, 7.3.8.6 and 7.3.8.9): merge indices, reference indices and
//! vector differences, turned into each block's motion (8.5.3.2) and its prediction.

use super::SliceDecoder;
use super::cu::Cu;
use crate::cabac::ctx;
use crate::error::Corrupt;
use crate::mvpred::Block;
use crate::picture::Motion;
use crate::tools::Tool;

impl SliceDecoder<'_> {
    /// `prediction_unit( )` for the block `b` (x, y, width, height within the coding unit),
    /// then its motion and its prediction. Says whether it was merged.
    pub(super) fn prediction_unit(
        &mut self,
        cu: &Cu,
        b: [usize; 4],
        part_idx: usize,
        skip: bool,
    ) -> Result<bool, Corrupt> {
        let [bx, by, w, h] = b;
        let block = Block {
            cb: [cu.x, cu.y],
            cb_size: 1 << cu.log2,
            x: cu.x + bx,
            y: cu.y + by,
            w,
            h,
            part_idx,
            part: cu.part,
        };
        let merge = skip || self.cabac.decision(ctx::MERGE_FLAG);
        let motion = if merge {
            let idx = self.merge_idx();
            if !skip {
                self.tools.hit(Tool::Merge);
            }
            self.merge_motion(&block, idx)
        } else {
            self.tools.hit(Tool::Amvp);
            self.amvp_unit(&block, cu.depth)?
        };
        self.check_motion(&motion)?;
        self.pic
            .motion
            .each(block.x >> 2, block.y >> 2, w >> 2, h >> 2, |m| *m = motion);
        self.predict_inter(&block, &motion);
        Ok(merge)
    }

    /// `merge_idx`: truncated unary to `MaxNumMergeCand` − 1, its first bin with a context.
    fn merge_idx(&mut self) -> usize {
        let most = self.p.max_merge.saturating_sub(1);
        if most == 0 || !self.cabac.decision(ctx::MERGE_IDX) {
            return 0;
        }
        let mut idx = 1;
        while idx < most && self.cabac.bypass() {
            idx += 1;
        }
        idx
    }

    /// The syntax of a prediction unit that isn't merged, and the motion it gives (8.5.3.2.1).
    fn amvp_unit(&mut self, block: &Block, depth: u8) -> Result<Motion, Corrupt> {
        // inter_pred_idc: PRED_L0, PRED_L1 or PRED_BI (table 9-47).
        let mut uses = [true, false];
        if self.p.b_slice {
            let small = block.w + block.h == 12;
            if !small
                && self
                    .cabac
                    .decision(ctx::INTER_PRED_IDC + usize::from(depth))
            {
                uses = [true, true];
            } else if self.cabac.decision(ctx::INTER_PRED_IDC + 4) {
                uses = [false, true];
            }
        }
        let active = [
            usize::from(self.sh.num_ref_idx_l0_active_minus1),
            usize::from(self.sh.num_ref_idx_l1_active_minus1),
        ];
        let mut motion = Motion::default();
        for list in 0..2 {
            if uses.get(list) != Some(&true) {
                continue;
            }
            let most = active.get(list).copied().unwrap_or(0);
            let ref_idx = if most > 0 { self.ref_idx(most) } else { 0 };
            let mvd = if list == 1 && self.sh.mvd_l1_zero && uses == [true, true] {
                [0, 0]
            } else {
                self.mvd_coding()?
            };
            let flag = self.cabac.decision(ctx::MVP_FLAG);
            let mvp = self.predict_vector(block, list, ref_idx, flag);
            if let (Some(mv), Some(r)) = (motion.mv.get_mut(list), motion.ref_idx.get_mut(list)) {
                // The sum wraps to 16 bits (8-157 to 8-160).
                *mv = [
                    (i32::from(mvp[0]) + mvd[0]) as i16,
                    (i32::from(mvp[1]) + mvd[1]) as i16,
                ];
                *r = ref_idx as i8;
            }
        }
        Ok(motion)
    }

    /// `ref_idx_lX`: truncated unary to `most`, its first two bins with contexts.
    fn ref_idx(&mut self, most: usize) -> usize {
        let mut idx = 0;
        while idx < most {
            let bin = match idx {
                0 | 1 => self.cabac.decision(ctx::REF_IDX + idx),
                _ => self.cabac.bypass(),
            };
            if !bin {
                break;
            }
            idx += 1;
        }
        idx
    }

    /// `mvd_coding( )` (7.3.8.9): a vector difference.
    fn mvd_coding(&mut self) -> Result<[i32; 2], Corrupt> {
        let mut greater0 = [false; 2];
        let mut greater1 = [false; 2];
        for g in &mut greater0 {
            *g = self.cabac.decision(ctx::MVD_GREATER0);
        }
        for (g, &g0) in greater1.iter_mut().zip(&greater0) {
            *g = g0 && self.cabac.decision(ctx::MVD_GREATER1);
        }
        let mut mvd = [0; 2];
        for ((v, &g0), &g1) in mvd.iter_mut().zip(&greater0).zip(&greater1) {
            if !g0 {
                continue;
            }
            let mut abs = 1;
            if g1 {
                // abs_mvd_minus2: order-1 Exp-Golomb.
                let mut k = 1;
                let mut value = 0i32;
                while self.cabac.bypass() {
                    value += 1 << k;
                    k += 1;
                    if k > 16 {
                        return Err(Corrupt);
                    }
                }
                abs = 2 + value + self.cabac.bypass_bits(k) as i32;
            }
            *v = if self.cabac.bypass() { -abs } else { abs };
        }
        Ok(mvd)
    }

    /// Refuses motion naming a reference picture its list doesn't hold.
    fn check_motion(&self, motion: &Motion) -> Result<(), Corrupt> {
        for (list, pictures) in self.refs.lists.iter().enumerate() {
            let (_, idx) = motion.of(list);
            if motion.uses(list) && idx >= pictures.len() {
                return Err(Corrupt);
            }
        }
        if !motion.uses(0) && !motion.uses(1) {
            return Err(Corrupt);
        }
        Ok(())
    }
}
