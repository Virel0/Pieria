//! Reconstructing a frame whose symbols are read: its rows of superblocks predicted,
//! reconstructed and filtered in turn, each handed on as soon as it is final, so that the
//! frames predicted from it needn't wait for the whole of it.

use std::sync::Arc;

use pieria_headers::vp9::FrameHeader;

use super::Stored;
use super::frame::Kept;
use crate::grid::Grid;
use crate::inter::Scale;
use crate::loopfilter;
use crate::picture::{Picture, Shared};
use crate::recon::{Recon, quantizers};
use crate::tape::Tape;

/// A frame to reconstruct.
pub(crate) struct Job {
    pub(crate) h: FrameHeader,
    pub(crate) grid: Arc<Grid>,
    /// The coefficients of each tile column.
    pub(crate) tapes: Vec<Tape>,
    /// The frames `LAST_FRAME` to `ALTREF_FRAME` name.
    pub(crate) held: [Option<Arc<Stored>>; 3],
    /// The frame, to fill.
    pub(crate) out: Arc<Stored>,
    /// `Lossless`.
    pub(crate) lossless: bool,
}

/// Makes every row of a frame final when the work on it ends, however it ends, so that no
/// frame waits for it for ever.
struct Finish<'a, T: Kept>(&'a Shared<T>);

impl<T: Kept> Drop for Finish<'_, T> {
    fn drop(&mut self) {
        self.0.finish();
    }
}

impl Job {
    /// Reconstructs the frame.
    pub(crate) fn run(&self) {
        match &*self.out {
            Stored::Low(shared) => self.run_as::<u8>(shared),
            Stored::High(shared) => self.run_as::<u16>(shared),
        }
    }

    /// [`Job::run`] in samples of `T`.
    fn run_as<T: Kept>(&self, shared: &Shared<T>) {
        let _finish = Finish(shared);
        let h = &self.h;
        let mut cur = Picture::over(shared);
        let (scratch, block, second) = Recon::<T>::buffers();
        let mut recon = Recon {
            grid: &self.grid,
            lossless: self.lossless,
            refs: std::array::from_fn(|i| {
                let picture = T::picture(self.held.get(i)?.as_deref().filter(|_| !h.intra())?)?;
                Some((picture, Scale::between(shared.size, picture.size)?))
            }),
            quant: quantizers(h),
            scratch,
            block,
            second,
        };
        let frame = loopfilter::Frame {
            grid: &self.grid,
            sharpness: h.loop_filter.sharpness,
        };
        let filtered = h.loop_filter.level != 0;
        let rows = shared.bands();
        for row in 0..rows {
            for (column, tape) in self.grid.columns.iter().zip(&self.tapes) {
                recon.row(&mut cur, column, tape, row);
            }
            // The row above is filtered once this one is reconstructed, as this one was
            // predicted from its samples before the filter; the filter changes the last
            // lines of the row above that one, which is final after it.
            if filtered && row > 0 {
                loopfilter::filter_rows(frame, &mut cur, (row - 1, row));
            }
            if row >= 2 {
                cur.publish(shared, row - 2);
            }
        }
        if filtered && rows > 0 {
            loopfilter::filter_rows(frame, &mut cur, (rows - 1, rows));
        }
        for row in rows.saturating_sub(2)..rows {
            cur.publish(shared, row);
        }
    }
}
