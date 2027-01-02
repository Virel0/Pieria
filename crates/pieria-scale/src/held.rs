//! The rows of a picture around the one worked on.

use crate::taps::MOST;

/// Rows given one at a time, or made, as few as an output row is made of: they stay in a processor's nearest
/// caches, where a whole picture would go to memory and back.
#[derive(Debug, Clone)]
pub(crate) struct Held {
    bytes: Vec<u8>,
    /// The row in each place, if any.
    rows: [Option<usize>; MOST],
}

impl Held {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Vec::new(),
            rows: [None; MOST],
        }
    }

    /// Row `y`'s place among `places`, of `bytes` each.
    fn place(y: usize, [places, bytes]: [usize; 2]) -> (usize, std::ops::Range<usize>) {
        let place = y % places.clamp(1, MOST);
        (place, place * bytes..(place + 1) * bytes)
    }

    /// Has row `y` in its place among `places`, of `bytes` each: `fill` puts it there if it isn't yet.
    pub(crate) fn hold(
        &mut self,
        y: usize,
        [places, bytes]: [usize; 2],
        fill: impl FnOnce(&mut [u8]),
    ) {
        let (place, within) = Self::place(y, [places, bytes]);
        if self.bytes.len() < places * bytes {
            self.bytes.resize(places * bytes, 0);
        }
        let (Some(held), Some(row)) = (self.rows.get_mut(place), self.bytes.get_mut(within)) else {
            return;
        };
        if *held != Some(y) {
            fill(row);
            *held = Some(y);
        }
    }

    /// Row `y`, which [`Held::hold`] had put among as many places.
    pub(crate) fn row(&self, y: usize, room: [usize; 2]) -> Option<&[u8]> {
        self.bytes.get(Self::place(y, room).1)
    }

    /// Forgets the rows of the picture before.
    pub(crate) fn forget(&mut self) {
        self.rows = [None; MOST];
    }
}
