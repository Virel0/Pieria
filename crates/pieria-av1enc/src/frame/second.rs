//! What a block adds to its [`Entry`] in a frame that predicts from two reference frames, one
//! shown before it and one after: which of them it uses, the second vector of a block that
//! uses both, and whether it was coded in skip mode. Frames with one reference leave every
//! block at the default, `LAST_FRAME` alone.

use super::{Entry, Grid, Mv};

/// `LAST_FRAME` and `BWDREF_FRAME` (6.10.24), the two reference frames blocks name here.
pub(crate) const LAST: i8 = 1;
/// See [`LAST`].
pub(crate) const BWDREF: i8 = 5;
/// `NONE`: no second reference frame.
pub(crate) const NONE: i8 = -1;

/// The reference frames of an inter block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Refs {
    /// `LAST_FRAME` alone: the frame shown before.
    #[default]
    Last,
    /// `BWDREF_FRAME` alone: the frame shown after.
    Back,
    /// Both, their predictions averaged (`LAST_FRAME` then `BWDREF_FRAME`).
    Both,
}

impl Refs {
    /// `RefFrame[ 0 ]` and `RefFrame[ 1 ]`.
    pub(crate) fn frames(self) -> [i8; 2] {
        match self {
            Self::Last => [LAST, NONE],
            Self::Back => [BWDREF, NONE],
            Self::Both => [LAST, BWDREF],
        }
    }

    /// Whether the block has two reference frames.
    pub(crate) fn compound(self) -> bool {
        self == Self::Both
    }
}

/// What a block adds to its [`Entry`] in a frame with two reference frames.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Second {
    /// The block's reference frames, if it is an inter block.
    pub(crate) refs: Refs,
    /// `Mvs[ 1 ]` of a block that uses both.
    pub(crate) mv: Mv,
    /// `SkipModes`.
    pub(crate) skip_mode: bool,
}

impl Grid {
    /// What the block at `r`, `c` adds to its entry.
    pub(crate) fn second(&self, r: usize, c: usize) -> Second {
        self.index(r, c)
            .and_then(|i| self.seconds.get(i))
            .copied()
            .unwrap_or_default()
    }

    /// `RefFrames[ r ][ c ]`: `INTRA_FRAME` and `NONE` for a block that isn't inter.
    pub(crate) fn frames(&self, r: usize, c: usize) -> [i8; 2] {
        match self.entry(r, c).inter {
            true => self.second(r, c).refs.frames(),
            false => [0, NONE],
        }
    }

    /// `Mvs[ r ][ c ]`.
    pub(crate) fn mvs(&self, r: usize, c: usize) -> [Mv; 2] {
        [self.entry(r, c).mv, self.second(r, c).mv]
    }

    /// Sets the entry at index `i` to `entry`, of a block with nothing to add.
    pub(super) fn put(&mut self, i: usize, entry: Entry) {
        if let Some(e) = self.entries.get_mut(i) {
            *e = entry;
        }
        if let Some(s) = self.seconds.get_mut(i) {
            *s = Second::default();
        }
    }

    /// Sets what the blocks of the square of `n` 4 × 4 blocks at `r`, `c` add to `second`.
    pub(crate) fn fill_second(&mut self, r: usize, c: usize, n: usize, second: Second) {
        if second == Second::default() {
            return;
        }
        let (rows, cols) = self.square(r, c, n);
        for r in rows {
            for c in cols.clone() {
                if let Some(s) = self.index(r, c).and_then(|i| self.seconds.get_mut(i)) {
                    *s = second;
                }
            }
        }
    }

    /// What the square of `n` 4 × 4 blocks at `r`, `c` adds, to put back later.
    pub(crate) fn save_seconds(&self, r: usize, c: usize, n: usize) -> Vec<Second> {
        let (rows, cols) = self.square(r, c, n);
        let mut out = Vec::with_capacity(n * n);
        for r in rows {
            for c in cols.clone() {
                out.push(self.second(r, c));
            }
        }
        out
    }

    /// Puts back what [`Grid::save_seconds`] took for the same square.
    pub(crate) fn restore_seconds(&mut self, r: usize, c: usize, n: usize, saved: &[Second]) {
        let (rows, cols) = self.square(r, c, n);
        let mut seconds = saved.iter();
        for r in rows {
            for c in cols.clone() {
                if let (Some(&s), Some(d)) = (
                    seconds.next(),
                    self.index(r, c).and_then(|i| self.seconds.get_mut(i)),
                ) {
                    *d = s;
                }
            }
        }
    }

    /// Copies what `tile` adds from its index `from` on into this grid, `len` entries from
    /// index `start`.
    pub(super) fn merge_seconds(&mut self, tile: &Grid, from: usize, start: usize, len: usize) {
        if let (Some(dst), Some(src)) = (
            self.seconds.get_mut(start..start + len),
            tile.seconds.get(from..from + len),
        ) {
            dst.copy_from_slice(src);
        }
    }
}
