//! Reconstructing a frame whose symbols are read: its rows of superblocks predicted,
//! reconstructed and filtered in turn, each handed on as soon as it is final, so that the
//! frames predicted from it needn't wait for the whole of it.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};

use pieria_headers::vp9::FrameHeader;

use super::Stored;
use super::coded::{Reader, Row};
use super::frame::Kept;
use crate::grid::Grid;
use crate::inter::Scale;
use crate::loopfilter::{self, Frame};
use crate::picture::{Picture, Shared};
use crate::recon::{Buffers, Recon, quantizers};
use crate::tape::Tape;

/// A frame's symbols.
pub(crate) enum Symbols {
    /// Read: its blocks and the coefficients of each tile column.
    Read(Grid, Vec<Tape>),
    /// To be read on this thread, a row before it is reconstructed.
    Unread(Box<Reader>),
    /// Coming from the thread that reads them, a row at a time; the rows go back to it, for their
    /// buffers.
    Coming(Receiver<Row>, Sender<Row>),
}

/// What a worker does.
pub(crate) enum Work {
    /// Reads a frame's symbols.
    Read(Box<Reader>, SyncSender<Row>, Receiver<Row>),
    /// Reconstructs a frame.
    Rebuild(Box<Job>),
}

impl Work {
    /// Does it.
    pub(crate) fn run(self) {
        match self {
            Self::Read(reader, to, back) => reader.run(&to, &back),
            Self::Rebuild(job) => job.run(),
        }
    }
}

/// A frame to reconstruct.
pub(crate) struct Job {
    pub(crate) h: FrameHeader,
    pub(crate) symbols: Symbols,
    /// The frames `LAST_FRAME` to `ALTREF_FRAME` name.
    pub(crate) held: [Option<Arc<Stored>>; 3],
    /// The frame, to fill.
    pub(crate) out: Arc<Stored>,
}

/// How many rows of superblocks may be read ahead of reconstructing them: those of a frame of
/// 1080 lines.
const AHEAD: usize = 17;

impl Job {
    /// The work of the frame, to be done at once by two threads or more: its symbols read, if they
    /// weren't, and the frame reconstructed.
    pub(crate) fn split(self) -> (Option<Work>, Work) {
        let Symbols::Unread(reader) = self.symbols else {
            return (None, Work::Rebuild(Box::new(self)));
        };
        let (to, coming) = sync_channel(AHEAD);
        let (give, back) = channel();
        let symbols = Symbols::Coming(coming, give);
        let rebuild = Work::Rebuild(Box::new(Self { symbols, ..self }));
        (Some(Work::Read(reader, to, back)), rebuild)
    }
}

/// Makes every row of a frame final when the work on it ends, however it ends, so that no
/// frame waits for it for ever.
struct Finish<'a, T: Kept>(&'a Shared<T>, Picture<T>);

impl<T: Kept> Drop for Finish<'_, T> {
    fn drop(&mut self) {
        self.1.finish(self.0);
    }
}

impl Job {
    /// Reconstructs the frame.
    pub(crate) fn run(self) {
        let out = Arc::clone(&self.out);
        match &*out {
            Stored::Low(shared) => self.run_as::<u8>(shared),
            Stored::High(shared) => self.run_as::<u16>(shared),
        }
    }

    /// [`Job::run`] in samples of `T`.
    fn run_as<T: Kept>(self, shared: &Shared<T>) {
        let mut finish = Finish(shared, Picture::over(shared));
        let h = &self.h;
        let mut frame = Rebuild {
            shared,
            cur: &mut finish.1,
            refs: std::array::from_fn(|i| {
                let picture = T::picture(self.held.get(i)?.as_deref().filter(|_| !h.intra())?)?;
                Some((picture, Scale::between(shared.size, picture.size)?))
            }),
            lossless: h.quantization.lossless(),
            quant: quantizers(h),
            filtered: h.loop_filter.level != 0,
            strengths: loopfilter::strengths(h.loop_filter.sharpness),
            buffers: Buffers::default(),
        };
        let rows = 0..shared.bands();
        match self.symbols {
            Symbols::Read(grid, tapes) => {
                for row in rows {
                    frame.row(&grid, (&tapes, row), row);
                }
            }
            Symbols::Unread(reader) => {
                let mut reading = reader.coded.read(&reader.h, &reader.grid);
                let mut read = Row::like(&reader.grid);
                for row in rows {
                    reader.row(&mut reading, &mut read, row);
                    frame.row(&read.grid, (&read.tapes, 0), row);
                }
            }
            Symbols::Coming(coming, back) => {
                for (row, read) in rows.zip(coming) {
                    frame.row(&read.grid, (&read.tapes, 0), row);
                    let _ = back.send(read);
                }
            }
        }
    }
}

/// A frame being reconstructed.
struct Rebuild<'a, T: Kept> {
    shared: &'a Shared<T>,
    cur: &'a mut Picture<T>,
    refs: [Option<(&'a Shared<T>, Scale)>; 3],
    lossless: bool,
    quant: [[[i32; 2]; 2]; 8],
    filtered: bool,
    strengths: loopfilter::Strengths,
    buffers: Buffers<T>,
}

impl<T: Kept> Rebuild<'_, T> {
    /// Reconstructs and filters row `row` of superblocks, whose blocks are in `grid` and whose
    /// coefficients are row `taped` of `tapes`, and hands on what is final.
    fn row(&mut self, grid: &Grid, (tapes, taped): (&[Tape], usize), row: usize) {
        let mut recon = Recon {
            grid,
            lossless: self.lossless,
            refs: self.refs,
            quant: self.quant,
            buffers: &mut self.buffers,
        };
        for (column, tape) in grid.columns.iter().zip(tapes) {
            recon.row(self.cur, column, (tape, taped), row);
        }
        // The filter runs over the row at once, so that all but its last lines, which
        // the filter of the row below changes, are final and others may predict from
        // them; the row below is predicted from this one's last row as it was before.
        self.cur.keep_last(row);
        if self.filtered {
            let strengths = &self.strengths;
            loopfilter::filter_rows(&Frame { grid, strengths }, self.cur, (row, row + 1));
        }
        self.cur
            .advance(self.shared, row, row + 1 == self.shared.bands());
    }
}
