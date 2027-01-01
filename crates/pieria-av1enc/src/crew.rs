//! Threads kept from one frame to the next. A frame is coded in a millisecond or two on as
//! many threads as the machine has, and starting and ending that many for each took a
//! fifteenth of the processor time a live encode has.
//!
//! What a frame's threads work on lies on the stack of the thread that codes it, which a
//! thread that outlives the frame may not borrow as far as the compiler can tell. So this
//! module takes the borrow's lifetime away, the crate's one use of `unsafe` outside `simd`,
//! and holds to it itself: [`Crew::share`] doesn't return, nor unwind, before every thread
//! that began the work has ended it, and no thread begins it after.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

/// Work several threads do at once: each calls it, and it returns once none is left.
type Shared = &'static (dyn Fn() + Sync);

/// Work for one thread.
type Own = Box<dyn FnOnce() + Send>;

/// Work threads are asked to share in.
struct Call {
    /// Which call it is.
    id: u64,
    work: Shared,
    /// How many more threads may begin it.
    wanted: usize,
    /// How many are at it.
    at_work: usize,
}

#[derive(Default)]
struct State {
    calls: Vec<Call>,
    own: VecDeque<Own>,
    /// The number the next call gets.
    next: u64,
    /// How many threads wait for work, and how many are being started for some.
    idle: usize,
    coming: usize,
    /// Whether the threads are to end once nothing is left.
    over: bool,
}

/// What a thread is given to do.
enum Task {
    Shared(u64, Shared),
    Own(Own),
}

impl State {
    /// The next thing to do, if there is any.
    fn take(&mut self) -> Option<Task> {
        if let Some(own) = self.own.pop_front() {
            return Some(Task::Own(own));
        }
        let call = self.calls.iter_mut().find(|call| call.wanted > 0)?;
        call.wanted -= 1;
        call.at_work += 1;
        Some(Task::Shared(call.id, call.work))
    }

    /// How many threads there is something to do for.
    fn wanted(&self) -> usize {
        self.own.len() + self.calls.iter().map(|call| call.wanted).sum::<usize>()
    }

    /// How many more there is something to do for than wait for it or are on their way.
    fn missing(&self) -> usize {
        self.wanted().saturating_sub(self.idle + self.coming)
    }
}

/// What the threads and those who give them work share.
#[derive(Default)]
struct Board {
    state: Mutex<State>,
    /// Told when there is something to do, or nothing any more.
    work: Condvar,
    /// Told when no thread is at a call any more.
    ended: Condvar,
}

impl Board {
    /// The state. No code that can stop short runs while it is locked, so it is whole
    /// whatever a lock says of a thread that did.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A thread's life: does what there is to do until told to end.
    fn serve(&self) {
        let mut state = self.state();
        state.coming -= 1;
        loop {
            if let Some(task) = state.take() {
                // One thread is woken for a call, and wakes the next while more are wanted.
                let more = state.idle > 0 && state.wanted() > 0;
                drop(state);
                if more {
                    self.work.notify_one();
                }
                match task {
                    Task::Own(work) => work(),
                    Task::Shared(id, work) => {
                        let _at = AtWork { board: self, id };
                        work();
                    }
                }
                state = self.state();
            } else if state.over {
                return;
            } else {
                state.idle += 1;
                state = (self.work.wait(state)).unwrap_or_else(PoisonError::into_inner);
                state.idle -= 1;
            }
        }
    }
}

/// A thread at a call's work, which it leaves when this is dropped, even if the work
/// stopped it.
struct AtWork<'a> {
    board: &'a Board,
    id: u64,
}

impl Drop for AtWork<'_> {
    fn drop(&mut self) {
        let mut state = self.board.state();
        if let Some(call) = state.calls.iter_mut().find(|call| call.id == self.id) {
            call.at_work -= 1;
            if call.at_work == 0 {
                self.board.ended.notify_all();
            }
        }
    }
}

/// A call on the board. Dropping it lets no more threads begin its work, waits for those
/// at it, and takes it down.
struct Posted<'a> {
    board: &'a Board,
    id: u64,
}

impl Drop for Posted<'_> {
    fn drop(&mut self) {
        let mut state = self.board.state();
        loop {
            let Some(at) = state.calls.iter().position(|call| call.id == self.id) else {
                return;
            };
            if let Some(call) = state.calls.get_mut(at) {
                call.wanted = 0;
                if call.at_work > 0 {
                    let ended = self.board.ended.wait(state);
                    state = ended.unwrap_or_else(PoisonError::into_inner);
                    continue;
                }
            }
            state.calls.swap_remove(at);
            return;
        }
    }
}

/// The threads. They are started as they are first needed, and end once this is dropped
/// and what they were given is done.
#[derive(Default)]
pub(crate) struct Crew(Arc<Board>);

impl std::fmt::Debug for Crew {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Crew").finish_non_exhaustive()
    }
}

impl Drop for Crew {
    fn drop(&mut self) {
        self.0.state().over = true;
        self.0.work.notify_all();
    }
}

impl Crew {
    /// Has `work` run on up to `count` threads at once, this one among them, and returns
    /// once every one that began it has ended it. A thread that is busy, or can't be
    /// started, is done without.
    pub(crate) fn share(&self, count: usize, work: &(dyn Fn() + Sync)) {
        let wanted = count.saturating_sub(1);
        if wanted == 0 {
            return work();
        }
        // SAFETY: only the lifetime changes. The reference is given to threads through the
        // call posted below alone, which `posted` takes down before this function returns or
        // unwinds, and so before `work` can end: its drop lets no further thread take the
        // reference, and waits until each that did has left the call, which a thread does
        // (`AtWork`) after its last use of it.
        #[expect(unsafe_code, reason = "a borrow that ends before the function does")]
        let shared = unsafe { std::mem::transmute::<&(dyn Fn() + Sync), Shared>(work) };
        let mut state = self.0.state();
        let id = state.next;
        state.next += 1;
        state.calls.push(Call {
            id,
            work: shared,
            wanted,
            at_work: 0,
        });
        let missing = state.missing();
        drop(state);
        let _posted = Posted { board: &self.0, id };
        self.0.work.notify_one();
        for _ in 0..missing {
            if !self.start() {
                break;
            }
        }
        work();
    }

    /// Has a thread do `work`, which it owns; false, with nothing done, if there is none
    /// and none can be started.
    pub(crate) fn give(&self, work: impl FnOnce() + Send + 'static) -> bool {
        let free = |state: &State| state.idle + state.coming > state.wanted();
        if !free(&self.0.state()) && !self.start() {
            return false;
        }
        self.0.state().own.push_back(Box::new(work));
        self.0.work.notify_one();
        true
    }

    /// Starts a thread; whether it could.
    fn start(&self) -> bool {
        let board = Arc::clone(&self.0);
        self.0.state().coming += 1;
        let started = thread::Builder::new().spawn(move || board.serve()).is_ok();
        if !started {
            self.0.state().coming -= 1;
        }
        started
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Barrier, Mutex, mpsc};
    use std::thread;

    use super::Crew;

    #[test]
    fn work_is_shared_by_threads_that_stay() {
        let crew = Crew::default();
        let seen = Mutex::new(HashSet::new());
        for round in 0..20 {
            // Each thread waits for the other three: all four are at it at once.
            let all = Barrier::new(4);
            let count = AtomicUsize::new(0);
            crew.share(4, &|| {
                all.wait();
                seen.lock().unwrap().insert(thread::current().id());
                count.fetch_add(1, Ordering::Relaxed);
            });
            // What was borrowed is no one's any more: all four have ended.
            assert_eq!(count.into_inner(), 4, "round {round}");
        }
        // The one here and three others; now and then one more was started before one that
        // had just ended its work was waiting for the next.
        let seen = seen.into_inner().unwrap().len();
        assert!((4..20).contains(&seen), "{seen}");
    }

    #[test]
    fn work_alone_runs_here() {
        let here = thread::current().id();
        let runs = AtomicUsize::new(0);
        for count in [0, 1] {
            Crew::default().share(count, &|| {
                assert_eq!(thread::current().id(), here);
                runs.fetch_add(1, Ordering::Relaxed);
            });
        }
        assert_eq!(runs.into_inner(), 2);
    }

    #[test]
    fn a_thread_that_stops_short_leaves_the_rest_whole() {
        let crew = Crew::default();
        for here in [true, false] {
            let me = thread::current().id();
            let all = Barrier::new(3);
            let ended = AtomicUsize::new(0);
            let shared = catch_unwind(AssertUnwindSafe(|| {
                crew.share(3, &|| {
                    all.wait();
                    if (thread::current().id() == me) == here {
                        panic!("as the test asks");
                    }
                    ended.fetch_add(1, Ordering::Relaxed);
                });
            }));
            assert_eq!(shared.is_err(), here);
            assert_eq!(ended.into_inner(), if here { 2 } else { 1 });
        }
        let runs = AtomicUsize::new(0);
        let all = Barrier::new(3);
        crew.share(3, &|| {
            all.wait();
            runs.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(runs.into_inner(), 3);
    }

    #[test]
    fn work_given_away_is_done_even_once_the_crew_is_let_go() {
        let (tell, told) = mpsc::channel();
        let crew = std::sync::Arc::new(Crew::default());
        for n in 0..8 {
            let (tell, inner) = (tell.clone(), std::sync::Arc::clone(&crew));
            // Work given away may share work in turn.
            assert!(crew.give(move || {
                let sum = AtomicUsize::new(0);
                inner.share(3, &|| {
                    sum.fetch_max(n, Ordering::Relaxed);
                });
                tell.send(sum.into_inner()).unwrap();
            }));
        }
        drop((crew, tell));
        let mut got: Vec<usize> = told.iter().collect();
        got.sort_unstable();
        assert_eq!(got, (0..8).collect::<Vec<_>>());
    }
}
