//! Work on a picture's rows that goes strictly from the top down, done by whichever thread
//! brings the row it waits for.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Locks `mutex`, whatever a thread that stopped left in it: the job is ended then.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Items taken in the order of their numbers, one at a time, each worked on with the state the
/// ones before it left.
#[derive(Debug)]
pub struct Chain<I, S>(Mutex<Inside<I, S>>);

#[derive(Debug)]
struct Inside<I, S> {
    waiting: BTreeMap<usize, I>,
    next: usize,
    /// Taken while a thread works on an item.
    state: Option<S>,
}

impl<I, S> Chain<I, S> {
    /// A chain that starts at item 0 with `state`.
    pub fn new(state: S) -> Self {
        Self(Mutex::new(Inside {
            waiting: BTreeMap::new(),
            next: 0,
            state: Some(state),
        }))
    }

    /// Brings item `number`. If it is the next one and no thread is at work here, this one
    /// does it with `work`, and any after it that have come by then; else whichever is.
    pub fn push(&self, number: usize, item: I, mut work: impl FnMut(usize, I, &mut S)) {
        let mut inside = lock(&self.0);
        inside.waiting.insert(number, item);
        // A thread at work looks for the next item under the same lock it gives the state back
        // under, so no item is left behind.
        let Some(mut state) = inside.state.take() else {
            return;
        };
        loop {
            let number = inside.next;
            let Some(item) = inside.waiting.remove(&number) else {
                inside.state = Some(state);
                return;
            };
            inside.next += 1;
            drop(inside);
            work(number, item, &mut state);
            inside = lock(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_are_worked_on_in_order_whoever_brings_them() {
        let chain = Chain::new(Vec::new());
        std::thread::scope(|s| {
            for t in 0..4 {
                let chain = &chain;
                s.spawn(move || {
                    for i in (0..400).rev().filter(|i| i % 4 == t) {
                        chain.push(i, 3 * i, |n, item, done: &mut Vec<_>| done.push((n, item)));
                    }
                });
            }
        });
        let done = lock(&chain.0).state.take().unwrap();
        assert!(done.into_iter().eq((0..400).map(|i| (i, 3 * i))));
    }
}
