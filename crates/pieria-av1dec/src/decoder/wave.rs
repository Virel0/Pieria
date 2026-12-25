//! A frame painted by several workers at once (`docs/decisions/av1-cpu-decoder.md`): each row
//! of superblocks is painted by one worker, in a band of the frame that is its own, and starts
//! once the row above is two superblocks ahead, as a block predicts from the samples above it
//! and above to its right. The filters follow in order, run by whichever worker ends a row
//! they were waiting for.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, PoisonError, RwLock};

use pieria_core::{Error, Limits};

use super::filters::{AnyFilters, STEP, done_after, steps};
use super::frame::{Found, conceal};
use super::job::{Task, held};
use super::merge::Left;
use crate::frame::FrameCtx;
use crate::painter::{Painter, Workspace};
use crate::picture::Image;
use crate::tile::Bounds;
use crate::tools::Tools;

/// How many superblocks of a row are painted, for the row below to wait for.
#[derive(Debug, Default)]
struct Progress {
    done: AtomicUsize,
    /// How many threads wait, so that nobody is woken where none does.
    waiting: AtomicUsize,
    lock: Mutex<()>,
    more: Condvar,
}

impl Progress {
    /// Says `done` superblocks are painted.
    fn set(&self, done: usize) {
        // In one order with a waiter's count and look: either this sees the waiter, or the
        // waiter sees what is done.
        self.done.store(done, Ordering::SeqCst);
        if self.waiting.load(Ordering::SeqCst) > 0 {
            // Not between a waiter's look and its wait.
            drop(held(&self.lock));
            self.more.notify_all();
        }
    }

    /// Waits until `n` superblocks are painted.
    fn wait(&self, n: usize) {
        if self.done.load(Ordering::SeqCst) >= n {
            return;
        }
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let mut lock = held(&self.lock);
        while self.done.load(Ordering::SeqCst) < n {
            lock = self.more.wait(lock).unwrap_or_else(PoisonError::into_inner);
        }
        drop(lock);
        self.waiting.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A frame being painted a row of superblocks apart from another.
#[derive(Debug)]
pub(super) struct Wave {
    /// What reading the frame left: read by its rows and filters, and let go at its end.
    left: RwLock<Left>,
    rows: Mutex<Rows>,
    /// How far each row is.
    progress: Vec<Progress>,
    /// The first row no worker took, as `rows` has it: looked at without the lock.
    next: AtomicUsize,
}

/// Where a frame's rows are.
#[derive(Debug)]
struct Rows {
    /// Each row's band of the frame: there until a worker takes the row, and from when it is
    /// painted until the bands above it are too.
    bands: Vec<Option<Image>>,
    taken: usize,
    painted: Vec<bool>,
    /// How many bands the frame has back, from the top.
    joined: usize,
    /// The frame as far as its bands are back, and its filters. None while a worker runs
    /// them, who looks for more to run before it puts them back.
    filtering: Option<Filtering>,
    tools: Tools,
    /// Whether a worker took what the frame found, the last thing done with it.
    ended: bool,
}

#[derive(Debug)]
struct Filtering {
    canvas: Image,
    filters: AnyFilters,
    /// The filters' next step.
    step: usize,
}

/// Lets go the workers that wait for a row of the frame, if the thread stops with a panic,
/// which the lints keep out of Pieria's code.
struct LetGo<'a>(&'a Wave);

impl Drop for LetGo<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.give_up();
        }
    }
}

/// `lock` to read, whatever a thread that stopped left of it.
fn read(lock: &RwLock<Left>) -> std::sync::RwLockReadGuard<'_, Left> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

impl Wave {
    /// The frame `f` describes, to be painted in `canvas` from what reading it `left`, with
    /// `filters` following.
    pub(super) fn new(
        f: &FrameCtx<'_>,
        mut canvas: Image,
        filters: AnyFilters,
        left: Left,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let bands = canvas.bands(f.sb4 * 4, limits)?;
        Ok(Self {
            left: RwLock::new(left),
            progress: bands.iter().map(|_| Progress::default()).collect(),
            next: AtomicUsize::new(0),
            rows: Mutex::new(Rows {
                painted: vec![false; bands.len()],
                bands: bands.into_iter().map(Some).collect(),
                taken: 0,
                joined: 0,
                filtering: Some(Filtering {
                    canvas,
                    filters,
                    step: 0,
                }),
                tools: Tools::default(),
                ended: false,
            }),
        })
    }

    /// Whether a row waits for a worker that would not wait itself: the row above is two
    /// superblocks ahead.
    pub(super) fn has_a_row(&self) -> bool {
        let next = self.next.load(Ordering::Relaxed);
        let above = next.checked_sub(1).map(|row| self.progress.get(row));
        next < self.progress.len()
            && above.is_none_or(|above| above.is_some_and(|p| p.done.load(Ordering::Relaxed) >= 2))
    }

    /// The first row no worker took, if there is one.
    pub(super) fn next_row(&self) -> Option<usize> {
        Some(self.next.load(Ordering::Relaxed)).filter(|&next| next < self.progress.len())
    }

    /// Lets go every worker that waits for a row, which won't be painted.
    fn give_up(&self) {
        self.progress.iter().for_each(|p| p.set(usize::MAX));
    }

    /// Paints the next row no worker took, if there is one, and runs the filters that waited
    /// for it. `woke` is called when a row may be worth another worker's while. Gives what
    /// decoding the frame found, if that was the last of the frame.
    pub(super) fn row(
        &self,
        task: &Task,
        workspace: &mut Workspace,
        woke: &dyn Fn(),
    ) -> Option<(Found, Tools)> {
        let taken = {
            let mut rows = held(&self.rows);
            let row = rows.taken;
            let band = rows.bands.get_mut(row).and_then(Option::take);
            band.map(|band| {
                rows.taken += 1;
                self.next.store(rows.taken, Ordering::Relaxed);
                (row, band)
            })
        };
        let Some((row, mut band)) = taken else {
            // A frame with no row at all still has to end.
            return self.settle(task, None);
        };
        let mut tools = Tools::default();
        // A row that stops halfway would leave the rows below waiting.
        let let_go = LetGo(self);
        self.paint(task, row, &mut band, (workspace, &mut tools), woke);
        drop(let_go);
        band.hand_down(usize::MAX);
        if let Some(progress) = self.progress.get(row) {
            progress.set(usize::MAX);
        }
        woke();
        self.settle(task, Some((row, band, tools)))
    }

    /// Paints row `row` of superblocks in `band`, or conceals what damaged tiles have of it.
    fn paint(
        &self,
        task: &Task,
        row: usize,
        band: &mut Image,
        (workspace, tools): (&mut Workspace, &mut Tools),
        woke: &dyn Fn(),
    ) {
        let f = task.setup.ctx_unread();
        let left = read(&self.left);
        let above = row
            .checked_sub(1)
            .and_then(|above| self.progress.get(above));
        let mi_row = row * f.sb4;
        for (number, tape) in left.tapes.iter().enumerate() {
            let at = task.setup.bounds(number);
            if !(at.row_start..at.row_end).contains(&mi_row) {
                continue;
            }
            let Some(tape) = tape else {
                let rows = Bounds {
                    row_start: mi_row,
                    row_end: at.row_end.min(mi_row + f.sb4),
                    ..at
                };
                conceal(band, &f, rows, task.setup.last.as_deref());
                continue;
            };
            let mut reel = tape.reel_at((mi_row - at.row_start) / f.sb4);
            let mut painter = Painter {
                f,
                picture: &mut *band,
                mi: &left.mi,
                tools: &mut *tools,
                at,
                with: &mut *workspace,
            };
            for col in (at.col_start..at.col_end).step_by(f.sb4) {
                let done = col / f.sb4 + 1;
                // Nothing predicts from above its tile.
                if let Some(above) = above.filter(|_| mi_row > at.row_start) {
                    above.wait(done + 1);
                }
                painter.superblock(&mut reel, mi_row, col);
                painter.picture.hand_down((col + f.sb4) * 4);
                if let Some(progress) = self.progress.get(row) {
                    progress.set(done);
                }
                if done == 2 {
                    woke();
                }
            }
        }
    }

    /// Takes back the band of a row that is `painted`, and runs the filters over the bands
    /// they may run over now, if no other worker is running them: that one looks again once it
    /// is done. Gives what decoding the frame found, once, when nothing is left to do.
    fn settle(
        &self,
        task: &Task,
        painted: Option<(usize, Image, Tools)>,
    ) -> Option<(Found, Tools)> {
        let f = task.setup.ctx_unread();
        let mut rows = held(&self.rows);
        if let Some((row, band, tools)) = painted {
            let rows = &mut *rows;
            rows.tools.add(&tools);
            if let (Some(to), Some(is)) = (rows.bands.get_mut(row), rows.painted.get_mut(row)) {
                (*to, *is) = (Some(band), true);
            }
        }
        loop {
            let mut filtering = rows.filtering.take()?;
            while rows.painted.get(rows.joined) == Some(&true) {
                let at = rows.joined;
                if let Some(band) = rows.bands.get_mut(at).and_then(Option::take) {
                    filtering.canvas.join(band);
                }
                rows.joined += 1;
            }
            let whole = rows.joined == rows.bands.len();
            let painted = rows.joined * f.sb4;
            // A step may end where the painted bands do: the band below was handed the line
            // above it as it is before the filters.
            let runs = |step: usize| step < steps(&f) && (whole || painted >= (step + 1) * STEP);
            if !runs(filtering.step) {
                if !whole || rows.ended {
                    rows.filtering = Some(filtering);
                    return None;
                }
                rows.ended = true;
                let tools = std::mem::take(&mut rows.tools);
                drop(rows);
                return Some(self.end(task, tools));
            }
            drop(rows);
            let mut tools = Tools::default();
            {
                let left = read(&self.left);
                let Filtering {
                    canvas,
                    filters,
                    step,
                } = &mut filtering;
                while runs(*step) {
                    let blocks = (&left.mi, &left.cdef_idx, &left.lr);
                    filters.step(&f, canvas, blocks, *step, &mut tools);
                    *step += 1;
                    let lines = done_after(&f, *step);
                    filters.publish(canvas, lines);
                    task.stored.picture.publish(lines);
                }
            }
            rows = held(&self.rows);
            rows.tools.add(&tools);
            rows.filtering = Some(filtering);
        }
    }

    /// Lets go what reading the frame left, and gives what decoding it found, `tools` being
    /// what its rows and filters counted.
    fn end(&self, task: &Task, tools: Tools) -> (Found, Tools) {
        // Every row is painted, so no worker reads it any more, or is about to stop.
        let mut left = self.left.write().unwrap_or_else(PoisonError::into_inner);
        left.mi.release(usize::MAX, &task.setup.pools.blocks);
        left.tapes = Vec::new();
        let mut all = std::mem::take(&mut left.tools);
        all.add(&tools);
        (left.found, all)
    }
}

#[cfg(test)]
mod tests;
