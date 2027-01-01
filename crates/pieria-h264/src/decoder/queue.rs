//! The pictures waiting for a worker, in decoding order, and the one order they may leave it
//! out of: a picture that predicts from no other may start ahead of its turn.
//!
//! A picture coded by itself takes several times as long as the pictures around it, and every
//! picture after it waits for its rows, so with all of them started in turn the other workers
//! caught up with it and stood idle while one thread read it
//! (`docs/benchmarks/2027-01-01-h264-cpu-ahead.md`). Started while the pictures before it are
//! still being decoded, it is done, or far ahead, by the time the ones after it begin. One
//! picture at a time is ahead of its turn, so the other workers go on in decoding order and
//! the earliest picture always runs: a damaged picture started ahead conceals from a picture
//! before it, and waits for that one only.
//!
//! The calling thread reads further ahead for this than the workers may decode: a picture
//! holds its samples from when a worker takes it, so only so many (`most`) may be taken and
//! not yet back with the calling thread, as many as before pictures were read ahead. The
//! picture ahead of its turn counts among them until its turn comes, back or not.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use super::job::Job;

/// What the queue asks of a picture waiting in it.
pub(crate) trait Waits {
    /// Whether it predicts from no other picture.
    fn alone(&self) -> bool;

    /// Its place in decoding order: pictures come to the queue in this order.
    fn index(&self) -> u64;
}

impl Waits for Job {
    fn alone(&self) -> bool {
        self.alone
    }

    fn index(&self) -> u64 {
        self.index
    }
}

/// The queue between the calling thread and the workers.
#[derive(Debug)]
pub(crate) struct Queue<J = Job> {
    state: Mutex<State<J>>,
    more: Condvar,
}

/// The picture taken ahead of its turn.
#[derive(Debug, Clone, Copy)]
struct Ahead {
    index: u64,
    /// Whether it is back with the calling thread.
    back: bool,
}

#[derive(Debug)]
struct State<J> {
    jobs: VecDeque<J>,
    /// No more pictures come.
    closed: bool,
    /// The workers still taking pictures.
    workers: usize,
    /// How many pictures may be taken and not yet back.
    most: usize,
    /// How many are, the picture ahead of its turn among them until its turn comes.
    out: usize,
    /// Whether a picture may be taken ahead of its turn at all.
    leads: bool,
    ahead: Option<Ahead>,
}

impl<J: Waits> State<J> {
    /// Once every picture before the one ahead of its turn is taken, it is ahead no longer.
    fn turn(&mut self) {
        let before = |j: &J, a: &Ahead| j.index() < a.index;
        if let Some(a) = self.ahead
            && !self.jobs.front().is_some_and(|j| before(j, &a))
        {
            self.ahead = None;
            if a.back {
                self.out = self.out.saturating_sub(1);
            }
        }
    }

    /// The picture a worker takes now, if it may take one, and whether ahead of its turn.
    fn next(&mut self) -> Option<(J, bool)> {
        self.turn();
        if self.out >= self.most {
            return None;
        }
        let alone = match self.ahead {
            None if self.leads => self.jobs.iter().position(Waits::alone).filter(|&at| at > 0),
            _ => None,
        };
        let job = match alone {
            Some(at) => self.jobs.remove(at)?,
            None => self.jobs.pop_front()?,
        };
        if alone.is_some() {
            self.ahead = Some(Ahead {
                index: job.index(),
                back: false,
            });
        }
        self.out += 1;
        Some((job, alone.is_some()))
    }
}

impl<J: Waits> Queue<J> {
    /// A queue no more than `most` of whose pictures are with the workers and not yet back;
    /// `leads` says whether a picture may be taken ahead of its turn.
    pub(crate) fn new(most: usize, leads: bool) -> Self {
        let state = State {
            jobs: VecDeque::new(),
            closed: false,
            workers: 0,
            most,
            out: 0,
            leads,
            ahead: None,
        };
        Self {
            state: Mutex::new(state),
            more: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<J>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a worker as taking pictures, before its thread starts.
    pub(crate) fn join(&self) {
        self.lock().workers += 1;
    }

    /// A worker stops. Once the last has, the pictures still waiting are given up, so no
    /// thread waits for them forever.
    pub(crate) fn leave(&self) {
        let mut state = self.lock();
        state.workers = state.workers.saturating_sub(1);
        let waiting = if state.workers == 0 {
            std::mem::take(&mut state.jobs)
        } else {
            VecDeque::new()
        };
        drop(state);
        drop(waiting);
    }

    /// Has `job` wait for a worker. Says whether one is left to take it; it is given up
    /// otherwise.
    pub(crate) fn push(&self, job: J) -> bool {
        let mut state = self.lock();
        if state.workers == 0 {
            drop(state);
            return false;
        }
        state.jobs.push_back(job);
        drop(state);
        self.more.notify_one();
        true
    }

    /// No more pictures come and none is taken back: the workers stop once those waiting are
    /// decoded.
    pub(crate) fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.most = usize::MAX;
        drop(state);
        self.more.notify_all();
    }

    /// The picture a worker decodes next, waiting for one; none once no more come. Says
    /// whether it was taken ahead of its turn: the first picture waiting that predicts from no
    /// other is taken first if no picture is ahead of its turn already, else the first in
    /// decoding order.
    pub(crate) fn take(&self) -> Option<(J, bool)> {
        let mut state = self.lock();
        loop {
            if let Some(taken) = state.next() {
                return Some(taken);
            }
            if state.closed && state.jobs.is_empty() {
                return None;
            }
            state = self
                .more
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// The place in decoding order of the picture ahead of its turn, if one is: it may wait
    /// for a picture before it that no worker has taken yet.
    pub(crate) fn ahead(&self) -> Option<u64> {
        let mut state = self.lock();
        state.turn();
        state.ahead.map(|a| a.index)
    }

    /// A picture is back with the calling thread, the one at `index` of decoding order if
    /// known: a worker may take another, but after the picture ahead of its turn only once
    /// its turn has come.
    pub(crate) fn back(&self, index: Option<u64>) {
        let mut state = self.lock();
        state.turn();
        match &mut state.ahead {
            Some(a) if Some(a.index) == index => a.back = true,
            _ => state.out = state.out.saturating_sub(1),
        }
        drop(state);
        self.more.notify_all();
    }
}

#[cfg(test)]
mod tests;
