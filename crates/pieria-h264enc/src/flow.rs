//! Which thread codes which row when: a wave of macroblock rows down each picture and across
//! pictures, after Meenderinck et al., "Parallel scalability of video decoders" (Journal of
//! Signal Processing Systems, 2009), whose dependencies an encoder has too.
//!
//! A row may be coded once the row above is ahead of it and the reference pictures' rows it can
//! reach are deblocked. Where it comes too close to the row above it is left, and its thread takes
//! other work: only a thread for which there is none waits. Nothing a row reads depends on when it
//! is coded, so every number of threads writes the same stream.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::chain::lock;
use crate::edge::Line;
use crate::look::{Costs, Look};
use crate::params::Shape;
use crate::picture::{Event, Picture, References};
use crate::row::{self, AHEAD, BELOW, Begun};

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

/// A row of a picture, and what the picture is predicted from.
#[derive(Debug)]
struct Place {
    picture: Arc<Picture>,
    references: References,
    row: usize,
}

impl Place {
    fn above(&self) -> Option<&Line> {
        let above = self.row.checked_sub(1)?;
        self.picture.lines.get(above)
    }
}

/// A row that came too close to the one above.
#[derive(Debug)]
struct Left {
    place: Place,
    begun: Box<Begun>,
    /// How many macroblocks of the row above it goes on after.
    after: usize,
}

impl Left {
    /// Whether it can go on now.
    fn ready(&self) -> bool {
        (self.place.above()).is_none_or(|above| above.done() >= self.after)
    }
}

#[derive(Debug, Default)]
struct State {
    /// Pictures to look at, and to compare.
    looks: VecDeque<Glance>,
    /// In coding order.
    active: VecDeque<Active>,
    /// Rows begun that no thread is at.
    left: Vec<Left>,
    /// No more pictures come.
    closed: bool,
    /// Nor is what is begun wanted.
    abandoned: bool,
}

impl State {
    /// Whether there is work no thread has taken.
    fn waits(&self) -> bool {
        !self.looks.is_empty() || !self.active.is_empty() || !self.left.is_empty()
    }

    /// Whether some of it can be done now.
    fn ready(&self) -> bool {
        let rows = || self.active.iter().any(Active::ready);
        !self.looks.is_empty() || self.left.iter().any(Left::ready) || rows()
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
    /// A row to code, from its beginning or from where it was left.
    Row(Place, Option<Box<Begun>>),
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
            state.abandoned = true;
            state.left.clear();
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
        let (place, begun) = match task {
            Task::Row(place, begun) => (place, begun),
            Task::Look(glance) => {
                match glance {
                    Glance::Measure(look, before) => look.measure(before.as_deref()),
                    Glance::Compare([look, last], costs) => {
                        let _ = costs.set(look.roughly(&last));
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
        let Place {
            picture,
            references,
            row,
        } = &place;
        let new = || Box::new(row::begin(picture, place.above()));
        let mut begun = begun.unwrap_or_else(new);
        match row::code(picture, references, *row, &mut begun, ahead) {
            None => picture.finish(&self.shape, *row, begun.row(), tell),
            Some(after) => self.leave(Left {
                place,
                begun,
                after,
            }),
        }
    }

    /// Leaves a row until the one above is further. This thread looks for work next, so for one that
    /// is by now.
    fn leave(&self, left: Left) {
        let mut state = lock(&self.state);
        // The row above may have been given up.
        if state.abandoned {
            return;
        }
        if let Some(above) = left.place.above() {
            above.want(left.after);
        }
        state.left.push(left);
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

/// The first picture to look at, or else a row left that can go on, or else the first row that can
/// be coded, of the first picture that has one.
fn take(state: &mut State) -> Option<Task> {
    if let Some(glance) = state.looks.pop_front() {
        return Some(Task::Look(glance));
    }
    if let Some(at) = state.left.iter().position(Left::ready) {
        let Left { place, begun, .. } = state.left.remove(at);
        return Some(Task::Row(place, Some(begun)));
    }
    let at = state.active.iter().position(Active::ready)?;
    let active = state.active.get_mut(at)?;
    let place = Place {
        picture: Arc::clone(&active.picture),
        references: active.references.clone(),
        row: active.next,
    };
    let task = Task::Row(place, None);
    active.next += 1;
    if active.next == active.picture.rows {
        state.active.remove(at);
    }
    Some(task)
}

#[cfg(test)]
mod tests {
    use crate::source::Source;
    use std::cell::RefCell;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Duration;

    use super::*;
    use crate::edge::Measure;
    use crate::params::{Header, Role};
    use crate::propagate::Worth;

    /// A key picture of 20 macroblocks by three, nothing of it coded.
    fn picture() -> (Shape, Arc<Picture>) {
        shown(Role::Key, 0)
    }

    /// One of `role`, whose lines are `moved` samples to the left.
    fn shown(role: Role, moved: usize) -> (Shape, Arc<Picture>) {
        let shape = Shape::new([320, 48], [25, 1], 0, [0; 2]).unwrap();
        let y: Vec<u8> = (moved..320 * 48 + moved)
            .map(|n| (n * n / 7777 % 251) as u8)
            .collect();
        let pool = Arc::<crate::picture::Pool>::default();
        let source = Source::of(&y, &y[..320 * 24], 320);
        let look = Look::new(&source, (20, 3));
        look.measure(None);
        let since_key = u64::from(role != Role::Key);
        let header = Header {
            role,
            references: since_key,
            since_key,
            keys: 1,
            between: 0,
            qp: 24,
        };
        let parts = (source, Arc::new(look), Worth::default());
        let picture = Picture::new(
            &shape,
            header,
            parts,
            [since_key as i16, 0],
            [1 << 20, 0],
            (pool, false),
        );
        (shape, Arc::new(picture))
    }

    fn left(picture: &Arc<Picture>, row: usize, after: usize) -> Left {
        let place = Place {
            picture: Arc::clone(picture),
            references: [None, None],
            row,
        };
        let begun = Box::new(row::begin(picture, place.above()));
        Left {
            place,
            begun,
            after,
        }
    }

    /// Lets a thread at work on the flow go, so that a test that fails doesn't hang.
    struct LetGo<'a>(&'a Flow);

    impl Drop for LetGo<'_> {
        fn drop(&mut self) {
            self.0.failed.store(true, Ordering::Relaxed);
            self.0.wake_all();
        }
    }

    /// Runs `work` beside another thread at work on `flow`, whose wait must end.
    fn beside(flow: &Flow, work: impl FnOnce()) {
        std::thread::scope(|s| {
            let let_go = LetGo(flow);
            let (ended, end) = channel();
            s.spawn(move || {
                flow.work();
                let _ = ended.send(());
            });
            // Long enough for it to find nothing to do.
            let early = end.recv_timeout(Duration::from_millis(50));
            assert_eq!(early, Err(RecvTimeoutError::Timeout));
            work();
            let ended = end.recv_timeout(Duration::from_secs(20));
            ended.expect("a thread waits for ever");
            std::mem::forget(let_go);
        });
    }

    #[test]
    fn a_row_left_and_taken_up_again_is_the_same() {
        let (shape, before) = picture();
        let flow = Flow::new(shape);
        flow.push(Arc::clone(&before), [None, None]);
        flow.close(false);
        flow.work();
        let references = [Some(before), None];

        let (_, picture) = shown(Role::P, 5);
        let line = &picture.lines[0];
        let mut first = row::begin(&picture, None);
        let below = RefCell::new(None);
        let stops = RefCell::new(Vec::new());
        // The row below goes on whenever the first says that it can, and no further.
        let ahead = || {
            let mut below = below.borrow_mut();
            let below = below.get_or_insert_with(|| row::begin(&picture, Some(line)));
            let after = row::code(&picture, &references, 1, below, || ());
            after.inspect(|after| line.want(*after));
            stops.borrow_mut().push((line.done(), after));
        };
        assert_eq!(row::code(&picture, &references, 0, &mut first, ahead), None);
        // Woken at the macroblock asked for each time, and at no other.
        let stops = stops.into_inner();
        assert_eq!(stops[0].0, AHEAD);
        assert!(stops.len() > 2 && stops.last().unwrap().1.is_none());
        for two in stops.windows(2) {
            assert!(two[0].1 > Some(two[0].0));
            assert_eq!(two[0].1, Some(two[1].0));
        }

        let (_, again) = shown(Role::P, 5);
        let mut above = row::begin(&again, None);
        let whole = row::code(&again, &references, 0, &mut above, || ());
        assert_eq!(whole, None);
        let mut at_once = row::begin(&again, Some(&again.lines[0]));
        let whole = row::code(&again, &references, 1, &mut at_once, || ());
        assert_eq!(whole, None);
        let shown = |begun: row::Begun| {
            let row = begun.row();
            format!("{:?} {:?} {:?}", row.strip, row.mbs, row.levels)
        };
        assert!(shown(below.into_inner().unwrap()) == shown(at_once));
        // And so is what the next one gets of it.
        let passed = |picture: &Picture| {
            let line = &picture.lines[1];
            let bottoms: Vec<_> = (0..20).map(|column| line.get(column)).collect();
            (bottoms, line.all(Measure::Bins, 20))
        };
        assert_eq!(passed(&picture), passed(&again));
    }

    #[test]
    fn a_thread_that_waits_takes_a_row_left_once_it_can_go_on() {
        for after in [AHEAD + 1, 13, 20] {
            let (shape, picture) = picture();
            let flow = Flow::new(shape);
            flow.leave(left(&picture, 1, after));
            flow.close(false);
            beside(&flow, || {
                let mut begun = row::begin(&picture, None);
                let ahead = || {
                    flow.wake_one();
                    // The other thread sees what is there now, not what there is a moment later.
                    std::thread::sleep(Duration::from_millis(5));
                };
                let after = row::code(&picture, &[None, None], 0, &mut begun, ahead);
                assert_eq!(after, None);
                // Nothing else wakes it.
                let done = || picture.lines[1].done() == 20;
                let mut tries = (0..2000).map(|_| std::thread::sleep(Duration::from_millis(5)));
                assert!(tries.any(|()| done()), "a row left is not taken up");
                picture.finish(&flow.shape, 0, begun.row(), |_| ());
            });
            assert!(!flow.failed() && lock(&flow.state).left.is_empty());
            assert_eq!(picture.ready(), 2);
        }
    }

    #[test]
    fn one_thread_leaves_no_row() {
        let (shape, picture) = picture();
        let flow = Flow::new(shape);
        flow.push(Arc::clone(&picture), [None, None]);
        flow.close(false);
        while !picture.output.done() {
            let task = take(&mut lock(&flow.state)).expect("a row to code");
            flow.run(task);
            assert!(lock(&flow.state).left.is_empty());
        }
    }

    #[test]
    fn rows_left_of_a_job_given_up_are_not_waited_for() {
        let (shape, picture) = picture();
        let flow = Flow::new(shape);
        // One is left before the job is given up and one, still at work then, after.
        flow.leave(left(&picture, 1, 20));
        beside(&flow, || {
            flow.close(true);
            flow.leave(left(&picture, 2, 20));
            assert!(lock(&flow.state).left.is_empty());
        });
        assert!(!flow.failed());
        assert_eq!(Arc::strong_count(&picture), 1);
    }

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

    #[test]
    fn a_row_left_below_one_whose_thread_stops_is_not_waited_for() {
        let (shape, picture) = picture();
        let flow = Flow::new(shape);
        flow.leave(left(&picture, 1, 20));
        flow.close(false);
        beside(&flow, || {
            std::thread::scope(|s| {
                let stopped = s.spawn(|| {
                    let _watch = Watch(&flow);
                    let mut begun = row::begin(&picture, None);
                    row::code(&picture, &[None, None], 0, &mut begun, || {
                        panic!("a stopped thread, as the test asks")
                    });
                });
                assert!(stopped.join().is_err());
            });
        });
        assert!(flow.failed());
    }
}
