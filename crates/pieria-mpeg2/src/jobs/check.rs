//! What a job from a reader made with [`super::Stream::checked`] promises, checked over again.

use super::Job;
use crate::frame::{Params, Refs};
use crate::headers::{ChromaFormat, Matrices};
use crate::macroblock::Ctx;
use crate::tables::TABLES;
use crate::through::through;

/// Whether `job`'s slices follow each other in its data, each a start code and macroblocks that can all
/// be read, and hold every macroblock of the picture once, in order: for the tests and fuzz targets.
#[doc(hidden)]
pub fn whole(job: &Job) -> bool {
    let s = &job.sequence;
    let params = Params {
        kind: job.kind,
        coding: job.coding,
        chroma: ChromaFormat::Yuv420,
        matrices: Matrices::default(),
        mb_width: s.coded_width() as usize / 16,
        mb_rows: s.mb_rows(job.coding.structure),
        second_field: job.second_field,
        extended_rows: s.height > 2800,
        mpeg1: None,
    };
    let ctx = Ctx {
        p: &params,
        refs: Refs::default(),
        t: &TABLES,
    };
    let alone = job.second_field && job.forward == Some(job.slot);
    // The row and column the next macroblock is due at, and where its slice is.
    let (mut row, mut column, mut at) = (0, 0, 0);
    for s in &job.slices {
        if column == params.mb_width {
            (row, column) = (row + 1, 0);
        }
        let end = at + s.size as usize;
        let Some([0, 0, 1, _, bytes @ ..]) = job.data.get(at..end) else {
            return false;
        };
        let got = through(&ctx, bytes, row, alone);
        if (s.offset as usize, s.row as usize, s.column as usize) != (at, row, column) || !got.whole
        {
            return false;
        }
        (column, at) = (got.until, end);
    }
    (row + 1, column, at) == (params.mb_rows, params.mb_width, job.data.len())
}
