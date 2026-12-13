//! `inter_frame_mode_info( )` (5.11.18) after `skip`, for the intra blocks that are all an
//! inter frame holds so far: `is_inter` 0, then the luma mode of 5.11.22 by the block's size.
//! There is no segmentation, CDEF or delta quantizer to code.

use pieria_core::Error;

use super::TileWriter;
use crate::cdf::at;
use crate::frame::Block;
use crate::tables::SIZE_GROUP;

impl TileWriter<'_> {
    /// `is_inter` and `y_mode` of the intra block `b`.
    pub(super) fn inter_frame_mode_info(&mut self, b: &Block) -> Result<(), Error> {
        // is_inter's context (8.3.2) counts intra neighbours: with both above and left
        // available and intra 3, with one of them 2, with neither 0.
        let ctx = match (b.r > 0, b.c > 0) {
            (true, true) => 3,
            (false, false) => 0,
            _ => 2,
        };
        let cdf = at(&mut self.cdfs.inter.is_inter, ctx, 3)?;
        self.w.symbol(0, cdf);
        // y_mode: intra blocks of inter frames use YModeCdf by size (MiSize 3 · bsl).
        let group = SIZE_GROUP.get(3 * b.bsl as usize).copied().unwrap_or(0);
        let cdf = at(&mut self.cdfs.inter.y_mode, usize::from(group), 14)?;
        self.w.symbol(usize::from(b.y_mode), cdf);
        Ok(())
    }
}
