//! How far a picture's decoding has got, a row of coding tree blocks at a time, and the loop
//! filters run on each row as soon as it can be: the deblocking filter once every block of the
//! row and of those above is decoded, sample adaptive offset on the lines no later edge
//! changes, which it writes to the picture others read ([`crate::finished::Picture`]).
//!
//! The deblocking filter changes up to three luma lines above a horizontal edge and one of
//! chroma, and an edge offset reads a line further, so the last four luma lines of a row (two
//! of chroma) wait for the row below. Intra prediction in the row below reads the row's last
//! line as it was before the filter, which is kept apart ([`Current::keep_line`]). The
//! filters read nothing of what comes after, so running them row by row gives the samples
//! running them over the whole picture gives, in whatever order its slices and tiles decode.

use pieria_headers::hevc::{Pps, Sps};

use crate::deblock::Deblock;
use crate::layout::Layout;
use crate::picture::Current;
use crate::sao::SampleOffset;
use crate::tools::Tools;

/// The luma lines at the end of a row of coding tree blocks that wait for the row below.
const WAITING: usize = 4;

/// How far a picture's rows of coding tree blocks have got.
#[derive(Debug, Default)]
pub(crate) struct Rows {
    /// How many blocks of each row aren't decoded yet.
    left: Vec<usize>,
    /// The rows from the top whose every block is decoded.
    decoded: usize,
    /// The rows from the top the deblocking filter has passed.
    pub(crate) deblocked: usize,
    /// The luma lines from the top that are finished.
    finished: usize,
}

impl Rows {
    /// None of the rows of a picture of `layout` decoded.
    pub(crate) fn reset(&mut self, layout: &Layout) {
        self.left.clear();
        self.left.resize(layout.ctbs_high, layout.ctbs_wide);
        (self.decoded, self.deblocked, self.finished) = (0, 0, 0);
    }

    /// Counts a block of `row` as decoded. Says whether the filters can go on.
    pub(crate) fn count(&mut self, row: usize) -> bool {
        if let Some(n) = self.left.get_mut(row) {
            *n = n.saturating_sub(1);
        }
        while self.left.get(self.decoded) == Some(&0) {
            self.decoded += 1;
        }
        self.decoded > self.deblocked
    }

    /// Counts every block as decoded, for a picture whose lost blocks are concealed.
    pub(crate) fn count_all(&mut self) {
        self.decoded = self.left.len();
    }
}

/// What the loop filters read besides the picture.
pub(crate) struct Filters<'a> {
    pub(crate) lay: &'a Layout,
    pub(crate) sps: &'a Sps,
    pub(crate) pps: &'a Pps,
    pub(crate) tools: &'a mut Tools,
}

impl Filters<'_> {
    /// Filters the rows of `pic` that are decoded and not filtered yet.
    pub(crate) fn run(&mut self, pic: &mut Current) {
        let lay = self.lay;
        while pic.rows.deblocked < pic.rows.decoded {
            let row = pic.rows.deblocked;
            let end = (row + 1) << lay.ctb_log2;
            if end < lay.height {
                pic.keep_line([end - 1, end / 2 - 1, end / 2 - 1]);
            }
            Deblock {
                lay,
                pps: self.pps,
                tools: self.tools,
            }
            .row(pic, row);
            pic.rows.deblocked = row + 1;
            let from = pic.rows.finished;
            let to = if end < lay.height {
                end - WAITING
            } else {
                lay.height
            };
            SampleOffset {
                lay,
                sps: self.sps,
                pps: self.pps,
            }
            .run(pic, from..to);
            pic.hand_on_motion(end.min(lay.height), row + 1, lay);
            if let Some(out) = &pic.out {
                out.publish(to);
            }
            pic.rows.finished = to;
            // The next lines' edge offsets still read the line above them.
            let [luma, cb, cr] = &mut pic.planes;
            luma.let_go(to - 1);
            cb.let_go(to / 2 - 1);
            cr.let_go(to / 2 - 1);
            // Of the blocks, the last line: the next row's blocks have it above them, and its
            // last samples aren't finished.
            pic.cells.let_go(end / 4 - 1);
            pic.motion.let_go(end / 4 - 1);
        }
    }
}
