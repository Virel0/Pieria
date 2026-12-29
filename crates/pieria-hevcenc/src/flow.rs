//! The threads' work: rows of coding tree blocks, each coded once the row above is two blocks
//! ahead (the wavefront of ITU-T H.265, 9.3.1 and 9.3.2.2; Meenderinck et al. 2009 for the wave)
//! and the pictures it is predicted from are reconstructed far enough down.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};

use pieria_videnc::chain::lock;

use crate::analyse::Coding;
use crate::cabac::Coder;
use crate::deblock;
use crate::hold;
use crate::picture::Picture;
use crate::plane::Strip;
use crate::row::{Below, Row};
use crate::sample::Sample;
use crate::tables::contexts::initial;
use crate::trial::Lambda;

/// A picture to code, and the pictures of its lists.
#[derive(Debug)]
pub(crate) struct Job<T> {
    /// The picture.
    pub(crate) picture: Arc<Picture<T>>,
    /// List 0's picture and list 1's.
    pub(crate) refs: [Option<Arc<Picture<T>>>; 2],
}

/// The pictures in work, for the threads to find rows in.
#[derive(Debug)]
pub(crate) struct Flow<T> {
    state: Mutex<State<T>>,
    wake: Condvar,
}

#[derive(Debug)]
struct State<T> {
    /// In coding order.
    jobs: VecDeque<Arc<Job<T>>>,
    /// Whether the encoder is gone.
    closed: bool,
    /// Whether a thread stopped in the middle of its work, so that the job can't end.
    failed: bool,
}

/// Closes a flow as failed if its thread stops in the middle of its work.
struct Watch<'a, T: Sample>(&'a Flow<T>);

impl<T: Sample> Drop for Watch<'_, T> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            lock(&self.0.state).failed = true;
            self.0.close();
        }
    }
}

impl<T: Sample> Job<T> {
    /// How many rows below its own a row reads of the pictures it is predicted from.
    fn reach(&self) -> usize {
        64usize.div_ceil(1 << self.picture.shape.ctu_log2)
    }

    /// Whether the next coding tree block of row `r` can be coded.
    fn ready(&self, r: usize) -> bool {
        let pic = &self.picture;
        let Some(row) = pic.rows.get(r) else {
            return false;
        };
        let column = row.done.load(Ordering::Acquire);
        let columns = row.below.len();
        if column >= columns {
            return false;
        }
        let above = r.checked_sub(1).and_then(|a| pic.rows.get(a));
        if above.is_some_and(|a| a.done.load(Ordering::Acquire) < (column + 2).min(columns)) {
            return false;
        }
        let needed = (r + 1 + self.reach()).min(pic.rows.len());
        let there = |p: &Arc<Picture<T>>| p.filtered.load(Ordering::Acquire) >= needed;
        column > 0 || self.refs.iter().flatten().all(there)
    }

    /// Codes row `r` for as long as it can go on, and leaves it parked or done.
    fn run(&self, r: usize, wake: &impl Fn()) {
        let pic = &*self.picture;
        let Some(shared) = pic.rows.get(r) else {
            return;
        };
        let columns = shared.below.len();
        let above = r.checked_sub(1).and_then(|a| pic.rows.get(a));
        let parked = lock(&shared.parked).take();
        let mut row = parked.unwrap_or_else(|| {
            let fresh = || initial(pic.header.kind, i32::from(pic.header.qp));
            let saved = above.and_then(|a| a.below.get(1)).and_then(|b| b.get());
            let contexts = saved.map_or_else(fresh, |b| b.contexts);
            let mut row = Box::new(Row::new(&pic.shape, r, Coder::new(contexts)));
            row.before = pic.header.qp;
            row
        });
        let refs = [0, 1].map(|l| self.refs.get(l).and_then(|p| p.as_deref()));
        let all = (r + 1 + self.reach()) >= pic.rows.len();
        let ready = if all {
            pic.shape.coded[1] + 64
        } else {
            (r + 1 + self.reach()) << pic.shape.ctu_log2
        };
        while row.column < columns {
            let column = row.column;
            if !self.ready(r) {
                *lock(&shared.parked) = Some(row);
                shared.taken.store(false, Ordering::Release);
                wake();
                return;
            }
            for c in [column, column + 1] {
                let left = above.and_then(|a| a.below.get(c)).and_then(|b| b.get());
                if let (Some(left), true) = (left, c > column || column == 0) {
                    row.take_above(c, left);
                }
            }
            let hold = hold::of(pic, r, column, &row);
            let mut coding = Coding {
                pic,
                refs: refs.map(|p| p.map(Picture::reference)),
                row: &mut row,
                ready,
                hold,
                lambda: Lambda::new(hold.qp, pic.shape.depth),
            };
            coding.tree_block(column);
            let hold = coding.hold;
            row.before = if hold.said { hold.qp } else { hold.before };
            let bits = row.coder.bits();
            let ends_row = column + 1 == columns;
            let ends_picture = ends_row && r + 1 == pic.rows.len();
            let mut bytes = row.coder.terminate(ends_picture);
            if ends_row && !ends_picture {
                bytes = row.coder.terminate(true);
            }
            if let Some(slot) = shared.below.get(column) {
                // The slot is this row's to fill, once.
                let _ = slot.set(Below {
                    bits,
                    ..row.leave(column)
                });
            }
            row.column += 1;
            if let Some(bytes) = bytes {
                let _ = shared.bytes.set(bytes);
                pic.uncoded.fetch_sub(1, Ordering::AcqRel);
            }
            shared.done.fetch_add(1, Ordering::AcqRel);
            wake();
        }
        self.filter(r, row);
        wake();
    }

    /// Filters the finished row `r`, and hands it on to be filtered across its upper edge
    /// once the row above has been.
    fn filter(&self, r: usize, mut row: Box<Row<T>>) {
        let pic = &*self.picture;
        deblock::within(&mut row, &pic.lists);
        let last = pic.rows.len() - 1;
        let publish = |number: usize, mut strip: Strip<T>| {
            strip.pad_out();
            if let Some(slot) = pic.strips.get(number) {
                let _ = slot.set(strip);
            }
            pic.filtered.fetch_add(1, Ordering::AcqRel);
        };
        pic.filter.push(r, row, |number, mut row, before| {
            if let Some(mut above) = before.take() {
                deblock::between(&mut above.strip, &mut row, &pic.lists);
                publish(number - 1, above.strip);
            }
            if number == last {
                publish(number, row.strip);
            } else {
                *before = Some(row);
            }
        });
    }
}

impl<T: Sample> Flow<T> {
    /// No pictures yet.
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(State {
                jobs: VecDeque::new(),
                closed: false,
                failed: false,
            }),
            wake: Condvar::new(),
        }
    }

    /// Adds a picture to code.
    pub(crate) fn add(&self, job: Job<T>) {
        lock(&self.state).jobs.push_back(Arc::new(job));
        self.wake.notify_all();
    }

    /// Ends the threads' work.
    pub(crate) fn close(&self) {
        lock(&self.state).closed = true;
        self.wake.notify_all();
    }

    /// Whether a thread stopped in the middle of its work.
    pub(crate) fn failed(&self) -> bool {
        lock(&self.state).failed
    }

    /// Codes rows until `enough` says so, as it is asked whenever something changed, or until
    /// the flow is closed.
    pub(crate) fn work(&self, enough: impl Fn() -> bool) {
        let _watch = Watch(self);
        let wake = || {
            drop(lock(&self.state));
            self.wake.notify_all();
        };
        loop {
            let mut state = lock(&self.state);
            let (job, r) = loop {
                state
                    .jobs
                    .retain(|j| !(j.picture.coded() && j.picture.whole()));
                if enough() || state.closed {
                    return;
                }
                let found = state.jobs.iter().find_map(|job| {
                    let rows = job.picture.rows.iter().enumerate();
                    let mut free =
                        rows.filter(|(r, row)| !row.taken.load(Ordering::Acquire) && job.ready(*r));
                    free.next().map(|(r, _)| (Arc::clone(job), r))
                });
                if let Some((job, r)) = found {
                    if let Some(row) = job.picture.rows.get(r) {
                        row.taken.store(true, Ordering::Release);
                    }
                    break (job, r);
                }
                state = match self.wake.wait(state) {
                    Ok(state) => state,
                    Err(poisoned) => poisoned.into_inner(),
                };
            };
            drop(state);
            job.run(r, &wake);
        }
    }
}

#[cfg(test)]
mod tests;
