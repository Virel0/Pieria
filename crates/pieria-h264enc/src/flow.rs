//! Which thread codes which row when: a wave of macroblock rows down each picture and across
//! pictures, after Meenderinck et al., "Parallel scalability of video decoders" (Journal of
//! Signal Processing Systems, 2009), whose dependencies an encoder has too.
//!
//! A row may be coded once the row above is ahead of it and the reference pictures' rows it can
//! reach are deblocked. Nothing a row reads depends on when it is coded, so every number of
//! threads writes the same stream.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::chain::lock;
use crate::look::{Costs, Look};
use crate::params::Shape;
use crate::picture::{Event, Picture, References};
use crate::row::{self, AHEAD, BELOW};

/// A picture some of whose rows no thread has taken yet.
#[derive(Debug)]
struct Active {
    picture: Arc<Picture>,
    references: References,
    /// The next row to take.
    next: usize,
}

impl Active {
    /// Whether the next row can be coded now.
    fn ready(&self) -> bool {
        let (rows, columns) = (self.picture.rows, self.picture.columns);
        let above = self.next.checked_sub(1);
        let above = above.and_then(|above| self.picture.lines.get(above));
        let reaches = |r: &Arc<Picture>| r.ready() >= (self.next + BELOW + 1).min(rows);
        above.is_none_or(|a| a.done() >= AHEAD.min(columns))
            && self.references.iter().flatten().all(reaches)
    }
}

#[derive(Debug, Default)]
struct State {
    /// Pictures to look at, and to compare.
    looks: VecDeque<Glance>,
    /// In coding order.
    active: VecDeque<Active>,
    /// No more pictures come.
    closed: bool,
}

impl State {
    /// Whether there is work no thread has taken.
    fn waits(&self) -> bool {
        !self.looks.is_empty() || !self.active.is_empty()
    }

    /// Whether some of it can be done now.
    fn ready(&self) -> bool {
        !self.looks.is_empty() || self.active.iter().any(Active::ready)
    }
}

/// Something to find out of pictures at half size.
#[derive(Debug)]
enum Glance {
    /// What there is to a picture after the one before it.
    Measure(Arc<Look>, Option<Arc<Look>>),
    /// What the first costs after the second.
    Compare([Arc<Look>; 2], Arc<OnceLock<Costs>>),
}

/// What a thread does next.
#[derive(Debug)]
enum Task {
    /// A row to code.
    Row(Arc<Picture>, References, usize),
    /// Pictures to look at.
    Look(Glance),
}

/// The pictures in work, shared by the threads that code them.
#[derive(Debug)]
pub(crate) struct Flow {
    shape: Shape,
    state: Mutex<State>,
    changed: Condvar,
    /// A thread stopped in the middle of its work, so the job can't end.
    failed: AtomicBool,
}

/// Sets [`Flow::failed`] if its thread stops before it is told that all is well.
struct Watch<'a>(&'a Flow);

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.failed.store(true, Ordering::Relaxed);
            self.0.wake_all();
        }
    }
}

impl Flow {
    pub(crate) fn new(shape: Shape) -> Self {
        Self {
            shape,
            state: Mutex::default(),
            changed: Condvar::new(),
            failed: AtomicBool::new(false),
        }
    }

    /// Whether a thread stopped in the middle of its work.
    pub(crate) fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Adds a picture to look at, `before` being the one before it.
    pub(crate) fn look(&self, look: Arc<Look>, before: Option<Arc<Look>>) {
        self.glance(Glance::Measure(look, before));
    }

    /// Adds pictures to be compared: what each of `looks` costs after `last`, once it is known.
    pub(crate) fn compare(
        &self,
        looks: impl Iterator<Item = Arc<Look>>,
        last: &Arc<Look>,
    ) -> Vec<Arc<OnceLock<Costs>>> {
        let one = |look| {
            let costs = Arc::default();
            self.glance(Glance::Compare(
                [look, Arc::clone(last)],
                Arc::clone(&costs),
            ));
            costs
        };
        looks.map(one).collect()
    }

    fn glance(&self, glance: Glance) {
        lock(&self.state).looks.push_back(glance);
        self.changed.notify_one();
    }

    /// Adds a picture to code.
    pub(crate) fn push(&self, picture: Arc<Picture>, references: References) {
        lock(&self.state).active.push_back(Active {
            picture,
            references,
            next: 0,
        });
        self.changed.notify_one();
    }

    /// Says that no more pictures come, or that the job is given up.
    pub(crate) fn close(&self, abandon: bool) {
        let mut state = lock(&self.state);
        state.closed = true;
        if abandon {
            state.active.clear();
            state.looks.clear();
        }
        drop(state);
        self.changed.notify_all();
    }

    /// Codes rows until no more pictures come and every row is taken.
    pub(crate) fn work(&self) {
        self.help(|state| state.closed && !state.waits());
    }

    /// Codes rows until `enough` says so, or the job fails.
    pub(crate) fn work_until(&self, enough: impl Fn() -> bool) {
        self.help(|_| enough());
    }

    fn help(&self, enough: impl Fn(&State) -> bool) {
        let _watch = Watch(self);
        let mut state = lock(&self.state);
        while !self.failed() && !enough(&state) {
            let Some(task) = take(&mut state) else {
                state = self.wait(state);
                continue;
            };
            let more = state.ready();
            drop(state);
            if more {
                self.changed.notify_one();
            }
            self.run(task);
            state = lock(&self.state);
        }
        // This thread may have been woken for a row it isn't going to take.
        if state.ready() {
            self.changed.notify_one();
        }
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let state = self.changed.wait(state);
        state.unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self, task: Task) {
        let (picture, references, row) = match task {
            Task::Row(picture, references, row) => (picture, references, row),
            Task::Look(glance) => {
                match glance {
                    Glance::Measure(look, before) => look.measure(before.as_deref()),
                    Glance::Compare([look, last], costs) => {
                        let _ = costs.set(look.against(Some(&last)).0);
                    }
                }
                return self.wake_all();
            }
        };
        let tell = |event| match event {
            Event::Strip => self.wake_one(),
            Event::Done => self.wake_all(),
        };
        let ahead = || self.wake_one();
        if let Some(coded) = row::code(&picture, &references, row, &self.failed, ahead) {
            picture.finish(&self.shape, row, coded, tell);
        }
    }

    /// Wakes a thread, whoever waits having either seen what changed or begun to wait.
    fn wake_one(&self) {
        drop(lock(&self.state));
        self.changed.notify_one();
    }

    fn wake_all(&self) {
        drop(lock(&self.state));
        self.changed.notify_all();
    }
}

/// The first picture to look at, or else the first row that can be coded, of the first picture
/// that has one.
fn take(state: &mut State) -> Option<Task> {
    if let Some(glance) = state.looks.pop_front() {
        return Some(Task::Look(glance));
    }
    let at = state.active.iter().position(Active::ready)?;
    let active = state.active.get_mut(at)?;
    let references = active.references.clone();
    let task = Task::Row(Arc::clone(&active.picture), references, active.next);
    active.next += 1;
    if active.next == active.picture.rows {
        state.active.remove(at);
    }
    Some(task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_stops_ends_every_wait() {
        let shape = Shape::new([64, 48], [25, 1], 0, [0; 2]).unwrap();
        let flow = Flow::new(shape);
        std::thread::scope(|s| {
            let waiting = s.spawn(|| flow.work());
            let stopped = s.spawn(|| {
                let _watch = Watch(&flow);
                panic!("a stopped thread, as the test asks");
            });
            assert!(stopped.join().is_err());
            waiting.join().unwrap();
        });
        assert!(flow.failed());
        // Nothing that waits for the lost work waits for ever.
        flow.work_until(|| false);
    }
}
