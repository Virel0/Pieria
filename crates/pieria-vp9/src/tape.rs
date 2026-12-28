//! What reading a tile column leaves for reconstruction besides the grid: each transform
//! block's coefficients ([`Tape`]), in the order they were read.

use pieria_core::{Error, Limits};

/// A coefficient that isn't 0, with its place in the transform block: the coefficient, of 20
/// bits at most with its sign, above the 10 bits of the place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Coef(i32);

impl Coef {
    #[inline(always)]
    pub(crate) fn new(value: i32, pos: u16) -> Self {
        Self(value << 10 | i32::from(pos & 1023))
    }

    #[inline(always)]
    pub(crate) fn value(self) -> i32 {
        self.0 >> 10
    }

    #[inline(always)]
    pub(crate) fn pos(self) -> usize {
        (self.0 & 1023) as usize
    }
}

/// The coefficients of a tile column's blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tape {
    /// How many coefficients of each transform block of each block that isn't skipped
    /// aren't 0.
    pub(crate) counts: Vec<u16>,
    /// Those coefficients, in scan order.
    pub(crate) coefs: Vec<Coef>,
    /// Where each row of superblocks starts in `counts` and in `coefs`.
    pub(crate) rows: Vec<[usize; 2]>,
}

impl Tape {
    /// Refused once the tape is larger than `limits` allow.
    pub(crate) fn within(&self, limits: &Limits) -> Result<(), Error> {
        let bytes = self.counts.len() * 2 + self.coefs.len() * 4 + self.rows.len() * 16;
        limits.allocation(bytes as u64, 0).map(|_| ())
    }

    /// Starts a row of superblocks.
    pub(crate) fn start_row(&mut self) {
        self.rows.push([self.counts.len(), self.coefs.len()]);
    }

    /// Takes the rows off.
    pub(crate) fn clear(&mut self) {
        self.counts.clear();
        self.coefs.clear();
        self.rows.clear();
    }
}
