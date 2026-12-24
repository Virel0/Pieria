//! Buffers kept for the next frame that needs one of their length, which spares the system
//! giving out and taking back memory with every frame ([`Pool`]).

use std::sync::{Arc, Mutex, PoisonError};

use crate::frame::Mi;
use crate::plane::Cell;

/// The most buffers a pool keeps. Frames in flight on 16 threads and the reference slots hold
/// some 30 frames of three planes, of which a few are free at a time.
const MOST: usize = 32;

/// Buffers free for reuse, shared by whoever holds it: of `T`, and of the cells of a grid of
/// them, where those are a type of their own.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pool<T>(Arc<Mutex<Vec<Vec<T>>>>, Arc<Mutex<Vec<Vec<Cell>>>>);

/// [`Pool::take`] from one of a pool's two lists.
fn take<T: Copy + Default>(free: &Mutex<Vec<Vec<T>>>, len: usize) -> Vec<T> {
    let mut free = free.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(at) = free.iter().rposition(|buffer| buffer.len() == len) {
        return free.remove(at);
    }
    let old = (!free.is_empty()).then(|| free.remove(0));
    drop(free);
    drop(old);
    vec![T::default(); len]
}

/// [`Pool::put`] to one of a pool's two lists.
fn put<T>(free: &Mutex<Vec<Vec<T>>>, buffer: Vec<T>) {
    if buffer.is_empty() {
        return;
    }
    let mut free = free.lock().unwrap_or_else(PoisonError::into_inner);
    if free.len() < MOST {
        free.push(buffer);
    }
}

impl<T: Copy + Default> Pool<T> {
    /// A buffer of `len` numbers: one that was put back, as it was then, if one has that
    /// length. If none has, the one put back first goes, so that those of a size no longer
    /// used don't stay.
    pub(crate) fn take(&self, len: usize) -> Vec<T> {
        take(&self.0, len)
    }
}

impl<T> Pool<T> {
    /// Keeps `buffer` for reuse, or frees it if there are many already.
    pub(crate) fn put(&self, buffer: Vec<T>) {
        put(&self.0, buffer);
    }
}

impl Pool<Mi> {
    /// [`Pool::take`] for the cells of a grid.
    pub(crate) fn take_cells(&self, len: usize) -> Vec<Cell> {
        take(&self.1, len)
    }

    /// [`Pool::put`] for the cells of a grid.
    pub(crate) fn put_cells(&self, buffer: Vec<Cell>) {
        put(&self.1, buffer);
    }
}

/// A decoder's pools.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pools {
    /// Planes of either kind of sample.
    pub(crate) bytes: Pool<u8>,
    pub(crate) words: Pool<u16>,
    /// The bands of a frame's grid of blocks, every value in them the default.
    pub(crate) blocks: Pool<Mi>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_comes_back_for_its_length_alone() {
        let pool = Pool::<u8>::default();
        let buffer = vec![7; 5];
        let place = buffer.as_ptr();
        pool.put(buffer);
        pool.put(vec![8; 6]);
        let again = pool.take(5);
        assert_eq!(again.as_ptr(), place);
        // None of 7 numbers: a new one, and the oldest left goes.
        assert_eq!(pool.take(7), [0; 7]);
        assert_eq!(pool.take(6), [0; 6]);
    }

    #[test]
    fn a_pool_keeps_so_many() {
        let pool = Pool::<u8>::default();
        for _ in 0..MOST + 9 {
            pool.put(vec![1; 3]);
        }
        pool.put(Vec::new());
        assert_eq!(pool.0.lock().unwrap().len(), MOST);
    }
}
