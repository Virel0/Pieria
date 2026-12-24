//! A block's motion vectors (5.11.26, 5.11.31 and 5.11.32): predicted from the stack of
//! candidates, and for the new ones a difference read on top.

use super::Block;
use crate::cdf;
use crate::consts::{block_height, block_width, imode};
use crate::ec::{Hint, Symbols};
use crate::frame::{FrameCtx, Mv};
use crate::tile::{Bounds, Tile};
use crate::tools::Tool;
use crate::util::at;

/// `INTRABC_DELAY_PIXELS` and `INTRABC_DELAY_SB64`.
const INTRABC_DELAY_PIXELS: i32 = 256;
const INTRABC_DELAY_SB64: i32 = 4;

/// `get_mode( refList )`: the single-reference mode a block's mode means for one list.
fn list_mode(y_mode: usize, list: usize) -> usize {
    use imode::*;
    if y_mode < NEAREST_NEARESTMV {
        return y_mode;
    }
    let (new, nearest, near): (&[usize], &[usize], &[usize]) = if list == 0 {
        (
            &[NEW_NEWMV, NEW_NEARESTMV, NEW_NEARMV],
            &[NEAREST_NEARESTMV, NEAREST_NEWMV],
            &[NEAR_NEARMV, NEAR_NEWMV],
        )
    } else {
        (
            &[NEW_NEWMV, NEAREST_NEWMV, NEAR_NEWMV],
            &[NEAREST_NEARESTMV, NEW_NEARESTMV],
            &[NEAR_NEARMV, NEW_NEARMV],
        )
    };
    if new.contains(&y_mode) {
        NEWMV
    } else if nearest.contains(&y_mode) {
        NEARESTMV
    } else if near.contains(&y_mode) {
        NEARMV
    } else {
        GLOBALMV
    }
}

/// Whether `mv` is a vector an intra block copy may use (`is_mv_valid`, 6.10.25): whole
/// samples, from inside the tile, and far enough behind the block in decoding order.
pub(crate) fn intrabc_valid(f: &FrameCtx<'_>, tile: &Bounds, b: &Block, mv: Mv) -> bool {
    let (bw, bh) = (block_width(b.size) as i32, block_height(b.size) as i32);
    if mv[0] & 7 != 0 || mv[1] & 7 != 0 {
        return false;
    }
    let mut top = b.row as i32 * 4 + i32::from(mv[0] >> 3);
    let mut left = b.col as i32 * 4 + i32::from(mv[1] >> 3);
    let (bottom, right) = (top + bh, left + bw);
    if b.has_chroma {
        if bw < 8 && f.sub_x == 1 {
            left -= 4;
        }
        if bh < 8 && f.sub_y == 1 {
            top -= 4;
        }
    }
    let edge = |mi: usize| mi as i32 * 4;
    if top < edge(tile.row_start)
        || left < edge(tile.col_start)
        || bottom > edge(tile.row_end)
        || right > edge(tile.col_end)
    {
        return false;
    }
    let sb_h = f.sb4 as i32 * 4;
    let active_sb_row = b.row as i32 * 4 / sb_h;
    let active_sb64_col = (b.col as i32 * 4) >> 6;
    let src_sb_row = (bottom - 1) / sb_h;
    let src_sb64_col = (right - 1) >> 6;
    let per_row = ((tile.col_end as i32 - tile.col_start as i32 - 1) >> 4) + 1;
    let active = active_sb_row * per_row + active_sb64_col;
    let src = src_sb_row * per_row + src_sb64_col;
    if src >= active - INTRABC_DELAY_SB64 {
        return false;
    }
    let gradient = 1 + INTRABC_DELAY_SB64 + i32::from(f.sb4 == 32);
    let wavefront = gradient * (active_sb_row - src_sb_row);
    src_sb_row <= active_sb_row && src_sb64_col < active_sb64_col - INTRABC_DELAY_SB64 + wavefront
}

/// A vector an intra block copy of `b` may use, if a search of places on a coarse grid of
/// the tile finds one: a test's writer asks before it chooses to copy.
pub(crate) fn some_intrabc_vector(f: &FrameCtx<'_>, tile: &Bounds, b: &Block) -> Option<Mv> {
    let (step_x, step_y) = (block_width(b.size).max(16), block_height(b.size).max(16));
    for top in (tile.row_start * 4..=b.row * 4).rev().step_by(step_y) {
        for left in (tile.col_start * 4..tile.col_end * 4).step_by(step_x) {
            let mv = [
                ((top as i32 - b.row as i32 * 4) * 8) as i16,
                ((left as i32 - b.col as i32 * 4) * 8) as i16,
            ];
            if intrabc_valid(f, tile, b, mv) {
                return Some(mv);
            }
        }
    }
    None
}

impl<S: Symbols> Tile<'_, S> {
    /// `read_mv_component( comp )`.
    fn read_mv_component(&mut self, ctx: usize, comp: usize) -> i32 {
        let hdr = self.f.hdr;
        let at_comp = ctx * 2 + comp;
        let sign = self.read(cdf::MV_SIGN, at_comp) == 1;
        if self.sym.crafting() && ctx == 0 {
            // A crafted vector stays within a few dozen samples of its prediction.
            self.sym.hint(Hint::Below(6));
        }
        let class = self.read(cdf::MV_CLASS, at_comp);
        let (whole, fr_table, fr_index, hp_table) = if class == 0 {
            let bit = self.read(cdf::MV_CLASS0_BIT, at_comp);
            (
                bit as i32,
                cdf::MV_CLASS0_FR,
                at_comp * 2 + bit,
                cdf::MV_CLASS0_HP,
            )
        } else {
            let mut d = 0;
            for i in 0..class {
                d |= (self.read(cdf::MV_BIT, at_comp * 10 + i) as i32) << i;
            }
            (d, cdf::MV_FR, at_comp, cdf::MV_HP)
        };
        let fr = if hdr.force_integer_mv {
            3
        } else {
            self.read(fr_table, fr_index) as i32
        };
        let hp = if hdr.allow_high_precision_mv {
            self.read(hp_table, at_comp) as i32
        } else {
            1
        };
        let mut mag = ((whole << 3) | (fr << 1) | hp) + 1;
        if class > 0 {
            mag += 2 << (class + 2);
        }
        if sign { -mag } else { mag }
    }

    /// `read_mv( ref )`: the vector `pred` with the difference read added.
    fn read_mv(&mut self, b: &Block, pred: Mv) -> Mv {
        let ctx = usize::from(b.use_intrabc);
        let joint = self.read(cdf::MV_JOINT, ctx);
        let mut diff = [0i32; 2];
        if joint & 2 != 0 {
            diff[0] = self.read_mv_component(ctx, 0);
        }
        if joint & 1 != 0 {
            diff[1] = self.read_mv_component(ctx, 1);
        }
        let limit = (1 << 14) - 1;
        let sum = [i32::from(pred[0]) + diff[0], i32::from(pred[1]) + diff[1]];
        if sum.iter().any(|c| c.abs() > limit) {
            // A vector a conformant stream can't hold (6.10.25): held to the largest.
            crate::conform::broken();
        }
        sum.map(|c| c.clamp(-limit, limit) as i16)
    }

    /// `assign_mv( isCompound )`.
    pub(crate) fn assign_mv(&mut self, b: &mut Block, compound: bool) {
        for list in 0..1 + usize::from(compound) {
            let mode = if b.use_intrabc {
                imode::NEWMV
            } else {
                list_mode(b.y_mode, list)
            };
            let st = &b.stack;
            let pred = if b.use_intrabc {
                self.intrabc_pred(b)
            } else if mode == imode::GLOBALMV {
                at(&st.global, list)
            } else {
                let pos = if mode == imode::NEARESTMV || (mode == imode::NEWMV && st.found <= 1) {
                    0
                } else {
                    b.ref_mv_idx
                };
                at(&at(&st.mvs, pos), list)
            };
            let mv = if mode == imode::NEWMV {
                if b.use_intrabc && self.sym.crafting() {
                    let (f, tile, block) = (self.f, self.at, b.clone());
                    if let Some(known) = some_intrabc_vector(&f, &tile, &block) {
                        let valid = |mv: Mv| intrabc_valid(&f, &tile, &block, mv);
                        self.sym.steer_mv(pred, &valid, known);
                    }
                }
                self.to.tools.hit(Tool::NewMv);
                self.read_mv(b, pred)
            } else {
                pred
            };
            if let Some(slot) = b.mv.get_mut(list) {
                *slot = mv;
            }
        }
        if b.use_intrabc && !intrabc_valid(&self.f, &self.at, b, b.mv[0]) {
            // A conformant stream copies only from where the tile is decoded (6.10.25); one
            // that doesn't predicts from whatever the frame holds there.
            crate::conform::broken();
        }
    }

    /// The vector an intra block copy's own is predicted from.
    fn intrabc_pred(&self, b: &Block) -> Mv {
        let st = &b.stack;
        let first = st.mvs[0][0];
        if first != [0, 0] {
            return first;
        }
        let second = st.mvs[1][0];
        if second != [0, 0] {
            return second;
        }
        let sb4 = self.f.sb4 as i32;
        if (b.row as i32) - sb4 < self.at.row_start as i32 {
            [0, (-(sb4 * 4 + INTRABC_DELAY_PIXELS) * 8) as i16]
        } else {
            [(-(sb4 * 4 * 8)) as i16, 0]
        }
    }
}
