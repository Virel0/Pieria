//! A frame's jobs handed to its threads: each thread takes the next job the plan gives,
//! does it, and tells the plan, until none is left.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;

use super::plan::{Plan, Step};
use super::turns::{Share, Turn};
use crate::ec::tokens::Tokens;
use crate::encoder::symbols::{self, Coder};

/// Ends the work for every thread if this one stops before it is told to.
pub(super) struct Fail<'a> {
    shared: &'a (Mutex<Plan>, Condvar),
    finished: bool,
}

impl Drop for Fail<'_> {
    fn drop(&mut self) {
        if !self.finished {
            if let Ok(mut plan) = self.shared.0.lock() {
                plan.fail();
            }
            self.shared.1.notify_all();
        }
    }
}

/// Has `work` run on `count` threads, this one among them: it starts two that share the
/// others between them, works, and waits for those two. So the thread that codes the frame
/// starts a few threads before it works, not all of them, and every thread is waited for
/// by the one that started it. A thread that can't be started is done without, as are
/// those it would have started.
pub(super) fn start<'scope, F>(
    scope: &'scope thread::Scope<'scope, '_>,
    work: &'scope F,
    count: usize,
) where
    F: Fn() -> Option<()> + Sync,
{
    let others = count.saturating_sub(1);
    let shares = [others / 2, others - others / 2];
    let started = shares.map(|share| {
        let more = move || start(scope, work, share);
        (share > 0).then(|| thread::Builder::new().spawn_scoped(scope, more).ok())
    });
    if count > 0 {
        work();
    }
    for handle in started.into_iter().flatten().flatten() {
        // A thread that stopped short has said so in what the threads share.
        let _ = handle.join();
    }
}

/// How many superblocks a thread takes to search at once at most, so that it asks for work,
/// which only one thread does at a time, once for several.
const BATCH: usize = 4;

/// The superblocks a thread searches before it asks for more work: tile, row and column.
pub(super) type Batch = [Option<(usize, usize, usize)>; BATCH];

/// The superblocks a thread is given beside the first.
type More = [Option<(usize, usize, usize)>; BATCH - 1];

/// What a thread did, to be told to the others.
enum Done {
    Searched(Batch),
    Again(usize, usize),
    Found(usize, usize, Tokens),
    Coded(usize, Coder, usize),
    Filtered,
}

/// A frame's jobs, each done by whichever thread takes it.
pub(super) trait Jobs: Sync {
    /// How many threads the frame is coded on.
    fn threads(&self) -> usize;
    /// Which threads its jobs run on, if other frames are coded beside it.
    fn share(&self) -> Option<Share<'_>> {
        None
    }
    /// Searches the superblocks of `batch`.
    fn searches(&self, batch: &Batch) -> Option<()>;
    /// Tries again the blocks of tile `t`'s row `k` that the search asked for.
    fn again(&self, t: usize, k: usize) -> Option<()>;
    /// The symbols of tile `t`'s row `k`.
    fn find(&self, t: usize, k: usize) -> Option<Tokens>;
    /// Filters the frame's superblock row `k`, or does the job numbered `k` of the rows'
    /// filtering where the plan has a row's in several.
    fn filter(&self, k: usize) -> Option<()>;
}

/// One thread's share of `jobs`: jobs from `shared` until none is left.
pub(super) fn work(jobs: &impl Jobs, shared: &(Mutex<Plan>, Condvar)) -> Option<()> {
    let mut guard = Fail {
        shared,
        finished: false,
    };
    let mut done = Done::Filtered;
    let mut turn = jobs.share().map(Turn::new);
    loop {
        if let Some(turn) = turn.as_mut() {
            turn.renew();
        }
        let mut plan = shared.0.lock().ok()?;
        match std::mem::replace(&mut done, Done::Filtered) {
            Done::Searched(batch) => {
                for (t, k, _) in batch.into_iter().flatten() {
                    plan.searched(t, k)?;
                }
            }
            Done::Again(t, k) => plan.tried(t, k)?,
            Done::Found(t, k, tokens) => plan.writing.found(t, k, tokens)?,
            Done::Coded(t, coder, symbols) => plan.writing.coded(t, coder, symbols)?,
            Done::Filtered => {}
        }
        let (step, more) = next(plan, &shared.1, jobs.threads(), turn.as_mut())?;
        done = match step {
            Step::Search(t, k, c) => {
                let mut batch: Batch = [None; BATCH];
                let all = std::iter::once(Some((t, k, c))).chain(more);
                for (slot, one) in batch.iter_mut().zip(all) {
                    *slot = one;
                }
                jobs.searches(&batch)?;
                Done::Searched(batch)
            }
            Step::Again(t, k) => {
                jobs.again(t, k)?;
                Done::Again(t, k)
            }
            Step::Write(symbols::Step::Find(t, k)) => Done::Found(t, k, jobs.find(t, k)?),
            Step::Write(symbols::Step::Code(t, mut coder, tokens)) => {
                coder.writer.replay(&tokens, &mut coder.cdfs);
                Done::Coded(t, coder, tokens.len())
            }
            Step::Filter(k) => {
                jobs.filter(k)?;
                Done::Filtered
            }
            Step::Write(_) | Step::Wait | Step::Stop => break,
        };
    }
    guard.finished = true;
    Some(())
}

/// The next step of `plan` that isn't to wait, waited for if need be; with a superblock to
/// search, more of them for the same thread, of `threads`.
fn next(
    mut plan: MutexGuard<'_, Plan>,
    more: &Condvar,
    threads: usize,
    mut turn: Option<&mut Turn<'_>>,
) -> Option<(Step, More)> {
    loop {
        match plan.step() {
            Step::Wait => {
                plan.waiting += 1;
                if let Some(turn) = turn.as_deref_mut() {
                    turn.give();
                }
                plan = more.wait(plan).ok()?;
                if let Some(turn) = turn.as_deref_mut() {
                    turn.take();
                }
                plan.waiting -= 1;
            }
            Step::Stop => {
                more.notify_all();
                return Some((Step::Stop, [None; BATCH - 1]));
            }
            step => {
                let others = match step {
                    Step::Search(..) => plan.more_searches(threads),
                    _ => [None; BATCH - 1],
                };
                // One thread is woken for a job, and wakes the next if there is another.
                if plan.waiting > 0 && plan.more() {
                    more.notify_one();
                }
                return Some((step, others));
            }
        }
    }
}
