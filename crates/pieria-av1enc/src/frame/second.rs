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

/// An [`Entry`] and a [`Second`] in twelve bytes, all zero for the default of both: frames
/// hold them by the hundred thousand, and threads copy them. A vector's components are
/// below 2^14 either way (5.11.32), which 16 bits hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Held {
    mvs: [[i16; 2]; 2],
    size: u8,
    y_mode: u8,
    /// [`Held::SKIP`] and the others.
    flags: u8,
    /// The [`Second::refs`], numbered.
    refs: u8,
}

impl Held {
    const SKIP: u8 = 1;
    const INTER: u8 = 2;
    const WRITTEN: u8 = 4;
    const SKIP_MODE: u8 = 8;

    #[inline]
    pub(super) fn new(entry: Entry, second: Second) -> Self {
        let flag = |set: bool, flag: u8| if set { flag } else { 0 };
        let short = |mv: Mv| mv.map(|v| v as i16);
        Self {
            mvs: [short(entry.mv), short(second.mv)],
            size: entry.size,
            y_mode: entry.y_mode,
            flags: flag(entry.skip, Self::SKIP)
                | flag(entry.inter, Self::INTER)
                | flag(entry.written, Self::WRITTEN)
                | flag(second.skip_mode, Self::SKIP_MODE),
            refs: second.refs as u8,
        }
    }

    #[inline]
    pub(super) fn entry(self) -> Entry {
        let [mv, _] = self.mvs;
        Entry {
            size: self.size,
            y_mode: self.y_mode,
            skip: self.flags & Self::SKIP != 0,
            inter: self.flags & Self::INTER != 0,
            mv: mv.map(i32::from),
            written: self.flags & Self::WRITTEN != 0,
        }
    }

    #[inline]
    pub(super) fn second(self) -> Second {
        let [_, mv] = self.mvs;
        Second {
            refs: match self.refs {
                0 => Refs::Last,
                1 => Refs::Back,
                _ => Refs::Both,
            },
            mv: mv.map(i32::from),
            skip_mode: self.flags & Self::SKIP_MODE != 0,
        }
    }
}

impl Grid {
    /// What the block at `r`, `c` adds to its entry.
    pub(crate) fn second(&self, r: usize, c: usize) -> Second {
        self.held(r, c).second()
    }

    /// `RefFrames[ r ][ c ]`: `INTRA_FRAME` and `NONE` for a block that isn't inter.
    pub(crate) fn frames(&self, r: usize, c: usize) -> [i8; 2] {
        let held = self.held(r, c);
        match held.entry().inter {
            true => held.second().refs.frames(),
            false => [0, NONE],
        }
    }

    /// `Mvs[ r ][ c ]`.
    pub(crate) fn mvs(&self, r: usize, c: usize) -> [Mv; 2] {
        self.held(r, c).mvs.map(|mv| mv.map(i32::from))
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Held, Refs, Second};

    #[test]
    fn what_is_held_comes_back_whole() {
        assert_eq!(size_of::<Held>(), 12);
        assert_eq!(
            Held::new(Entry::default(), Second::default()),
            Held::default()
        );
        for bits in 0..16u8 {
            for refs in [Refs::Last, Refs::Back, Refs::Both] {
                let entry = Entry {
                    size: bits % 5,
                    y_mode: 25 - bits,
                    skip: bits & 1 != 0,
                    inter: bits & 2 != 0,
                    mv: [-(1 << 14), 1 << 14],
                    written: bits & 4 != 0,
                };
                let second = Second {
                    refs,
                    mv: [1 << 14, -3],
                    skip_mode: bits & 8 != 0,
                };
                let held = Held::new(entry, second);
                assert_eq!((held.entry(), held.second()), (entry, second));
            }
        }
    }
}
