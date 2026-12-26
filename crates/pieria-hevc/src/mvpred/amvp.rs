//! Motion vector prediction for blocks that send a vector difference (ITU-T H.265, 8.5.3.2.6
//! and 8.5.3.2.7): a candidate from the blocks to the left, one from those above, each scaled
//! when it refers to another picture, and the temporal one.

use super::{Block, spatial_vector};
use crate::picture::Motion;
use crate::slice::SliceDecoder;
use crate::tools::Tool;

impl SliceDecoder<'_> {
    /// `mvpLX` for `list` and `ref_idx` of block `b`: candidate `flag` of its list.
    pub(crate) fn predict_vector(
        &mut self,
        b: &Block,
        list: usize,
        ref_idx: usize,
        flag: bool,
    ) -> [i16; 2] {
        let (x, y, w, h) = (b.x as i32, b.y as i32, b.w as i32, b.h as i32);
        let left = [(x - 1, y + h), (x - 1, y + h - 1)].map(|(xn, yn)| self.neighbour(b, xn, yn));
        let above = [(x + w, y - 1), (x + w - 1, y - 1), (x - 1, y - 1)]
            .map(|(xn, yn)| self.neighbour(b, xn, yn));
        let is_scaled = left.iter().any(Option::is_some);
        let mut a = self
            .same_picture(&left, list, ref_idx)
            .or_else(|| self.any_picture(&left, list, ref_idx));
        let mut bb = self.same_picture(&above, list, ref_idx);
        if !is_scaled {
            if bb.is_some() {
                a = bb;
            }
            bb = self.any_picture(&above, list, ref_idx);
        }
        // The spatial candidates first, one if they are alike.
        let mut spatial = [a, bb.filter(|_| a != bb)].into_iter().flatten();
        if let Some(mv) = spatial.nth(usize::from(flag)) {
            return mv;
        }
        // The temporal one comes after them, so it is only looked for where it is the next; and
        // after it zeros.
        if usize::from(flag) != usize::from(a.is_some() || bb.is_some()) {
            return [0; 2];
        }
        let temporal = self.temporal([b.x, b.y, b.w, b.h], list, ref_idx);
        if temporal.is_some() {
            self.tools.hit(Tool::AmvpTemporal);
        }
        temporal.unwrap_or_default()
    }

    /// The first of `blocks` with a vector to the very picture `ref_idx` of `list` names, in
    /// `list` first, then in the other list.
    fn same_picture(
        &self,
        blocks: &[Option<Motion>],
        list: usize,
        ref_idx: usize,
    ) -> Option<[i16; 2]> {
        let target = self.refs.entry(list, ref_idx).poc;
        blocks.iter().flatten().find_map(|m| {
            [list, 1 - list].into_iter().find_map(|l| {
                let (mv, idx) = m.of(l);
                (m.uses(l) && self.refs.entry(l, idx).poc == target).then_some(mv)
            })
        })
    }

    /// The first of `blocks` with a vector to a picture marked as `ref_idx` of `list` is
    /// (long-term or short-term), scaled by the pictures' distances if both are short-term.
    fn any_picture(
        &mut self,
        blocks: &[Option<Motion>],
        list: usize,
        ref_idx: usize,
    ) -> Option<[i16; 2]> {
        let target = self.refs.entry(list, ref_idx);
        let (mv, scaled) = blocks.iter().flatten().find_map(|m| {
            [list, 1 - list].into_iter().find_map(|l| {
                let (mv, idx) = m.of(l);
                let other = self.refs.entry(l, idx);
                spatial_vector(mv, other, target, self.poc).filter(|_| m.uses(l))
            })
        })?;
        if scaled {
            self.tools.hit(Tool::AmvpScaled);
        }
        Some(mv)
    }
}
