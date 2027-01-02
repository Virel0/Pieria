//! What a macroblock of an MBAFF frame found outside itself, kept while it is decoded. It asks
//! for the same few places many times (left of each row of blocks, above, above right, above
//! left, `mbAddrA` and `mbAddrB`), for CABAC's contexts, vector prediction and intra
//! prediction, and each answer takes table 6-4's cases between pairs of either kind.

use std::cell::Cell;

/// How many places a macroblock's lookups are kept for.
const SLOTS: usize = 20;

/// Slots of [`Seen`]: luma blocks left of each of the four rows of blocks, from their top left
/// sample and (`+ 1`) their bottom right one.
pub(crate) const LEFT: usize = 0;
/// The luma block above and left of the macroblock.
pub(crate) const ABOVE_LEFT: usize = 8;
/// The luma blocks above each of the four columns of blocks.
pub(crate) const ABOVE: usize = 9;
/// The luma block above and right of the macroblock.
pub(crate) const ABOVE_RIGHT: usize = 13;
/// The chroma blocks left of the two rows of blocks.
pub(crate) const CHROMA_LEFT: usize = 14;
/// The chroma blocks above the two columns of blocks.
pub(crate) const CHROMA_ABOVE: usize = 16;
/// `mbAddrA`, then `mbAddrB`.
pub(crate) const MB_LEFT: usize = 18;

/// A lookup's answer: a macroblock and two numbers that go with it, as the one asking gives
/// them.
pub(crate) type Answer = Option<(usize, usize, usize)>;

/// The lookups one macroblock made, for the macroblock, slice and kind they were made for. An
/// entry counts only if made in the current generation, which a new macroblock starts.
#[derive(Debug)]
pub(crate) struct Seen {
    /// The macroblock's grid index, the slice and whether it is a field macroblock;
    /// `usize::MAX` for none.
    key: Cell<(usize, u32, bool)>,
    generation: Cell<u32>,
    /// Each slot's generation, macroblock (`u32::MAX` for none) and two numbers.
    slots: [Cell<[u32; 4]>; SLOTS],
    /// The sides of one macroblock whose pair lies among pairs of its own kind.
    pub(crate) plain: Plain,
}

/// For one macroblock and slice, what [`crate::picture::Current::plain`] found: each part by
/// itself, so that asking again reads the one it asks for.
#[derive(Debug)]
pub(crate) struct Plain {
    /// The macroblock (`usize::MAX` for none) and the slice.
    pub(crate) key: Cell<(usize, u32)>,
    /// How many rows of the grid up the macroblock above it is where its pair lies among
    /// pairs of its own kind, else 0.
    pub(crate) up: Cell<u8>,
    /// The macroblocks on its four sides, `usize::MAX` where there is none.
    pub(crate) sides: [Cell<usize>; 4],
}

impl Plain {
    /// Nothing kept.
    fn forget(&self) {
        self.key.set((usize::MAX, 0));
    }
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            key: Cell::new((usize::MAX, 0, false)),
            generation: Cell::new(1),
            slots: std::array::from_fn(|_| Cell::new([0; 4])),
            plain: Plain {
                key: Cell::new((usize::MAX, 0)),
                up: Cell::new(0),
                sides: std::array::from_fn(|_| Cell::new(usize::MAX)),
            },
        }
    }
}

impl Seen {
    /// Forgets every answer kept, as the macroblocks around may have changed.
    pub(crate) fn forget(&self) {
        self.key.set((usize::MAX, 0, false));
        self.plain.forget();
    }

    /// What lookup `slot` of a macroblock (`key`: its grid index, slice, and whether it is a
    /// field macroblock) gave, or gives now through `find`, kept for asking again. The
    /// macroblocks around must not change while the same macroblock asks: a new picture,
    /// slice or pair kind calls [`Seen::forget`].
    #[inline]
    pub(crate) fn get(
        &self,
        key: (usize, u32, bool),
        slot: usize,
        find: impl FnOnce() -> Answer,
    ) -> Answer {
        if self.key.get() != key {
            self.key.set(key);
            self.next_generation();
        }
        let generation = self.generation.get();
        let Some(cell) = self.slots.get(slot) else {
            return find();
        };
        let [made, mb, a, b] = cell.get();
        if made == generation {
            return (mb != u32::MAX).then_some((mb as usize, a as usize, b as usize));
        }
        let found = find();
        let packed = match found {
            None => Some([generation, u32::MAX, 0, 0]),
            Some((mb, a, b)) => u32::try_from(mb)
                .ok()
                .filter(|&mb| mb != u32::MAX)
                .zip(u32::try_from(a).ok().zip(u32::try_from(b).ok()))
                .map(|(mb, (a, b))| [generation, mb, a, b]),
        };
        if let Some(p) = packed {
            cell.set(p);
        }
        found
    }

    /// Starts a generation, every slot then unanswered. When the count would wrap, the slots
    /// are cleared, so an answer kept before can't count again.
    fn next_generation(&self) {
        match self.generation.get().checked_add(1) {
            Some(next) => self.generation.set(next),
            None => {
                for s in &self.slots {
                    s.set([0; 4]);
                }
                self.generation.set(1);
            }
        }
    }
}

#[cfg(test)]
mod tests;
