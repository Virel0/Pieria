//! Large byte buffers kept for reuse within a thread. Reading every frame of a film allocates a
//! buffer per frame; an allocator that maps each large allocation afresh (musl's, which the
//! static Linux build uses) then spends more time on fresh pages than on the copy itself. A
//! job that reads frames and is done with them hands their buffers back with [`give`], and the
//! next [`take`] reuses one.

use std::cell::RefCell;

/// Buffers smaller than this aren't kept: allocators serve them from their heaps cheaply.
const KEEP_FROM: usize = 64 * 1024;

/// The most buffers kept, and the most bytes they may hold in all.
const MAX_KEPT: usize = 32;
const MAX_BYTES: usize = 64 * 1024 * 1024;

thread_local! {
    static KEPT: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

/// A buffer of `len` zero bytes: one handed back earlier with room for it, if one was kept,
/// else a new one.
pub fn take(len: usize) -> Vec<u8> {
    let reused = if len >= KEEP_FROM {
        KEPT.with(|kept| {
            let mut kept = kept.borrow_mut();
            let fit = kept
                .iter()
                .enumerate()
                .filter(|(_, b)| b.capacity() >= len)
                .min_by_key(|(_, b)| b.capacity())
                .map(|(i, _)| i)?;
            Some(kept.swap_remove(fit))
        })
    } else {
        None
    };
    let mut buffer = reused.unwrap_or_default();
    buffer.clear();
    buffer.resize(len, 0);
    buffer
}

/// Hands a buffer back for [`take`] to reuse, if it's large enough to be worth keeping and
/// there's room; otherwise it's freed.
pub fn give(buffer: Vec<u8>) {
    if buffer.capacity() < KEEP_FROM {
        return;
    }
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        let held: usize = kept.iter().map(Vec::capacity).sum();
        if kept.len() < MAX_KEPT && held.saturating_add(buffer.capacity()) <= MAX_BYTES {
            kept.push(buffer);
        }
    });
}

#[cfg(test)]
mod tests;
