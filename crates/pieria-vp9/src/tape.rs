//! What reading a tile column leaves for reconstruction besides the grid: each transform
//! block's coefficients ([`Tape`]), in the order they were read.

use pieria_core::{Error, Limits};

/// The coefficients of a tile column's blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tape {
    /// The number of coefficients read for each transform block of each block that isn't
    /// skipped, up to the last one that isn't 0 (`c` at the end of 6.4.24).
    pub(crate) eobs: Vec<u16>,
    /// Those coefficients, `Tokens` in scan order.
    pub(crate) coefs: Vec<i32>,
    /// Where each row of superblocks starts in `eobs` and in `coefs`.
    pub(crate) rows: Vec<[usize; 2]>,
}

impl Tape {
    /// Refused once the tape is larger than `limits` allow.
    pub(crate) fn within(&self, limits: &Limits) -> Result<(), Error> {
        let bytes = self.eobs.len() * 2 + self.coefs.len() * 4 + self.rows.len() * 16;
        limits.allocation(bytes as u64, 0).map(|_| ())
    }

    /// Starts a row of superblocks.
    pub(crate) fn start_row(&mut self) {
        self.rows.push([self.eobs.len(), self.coefs.len()]);
    }

    /// Takes the rows off.
    pub(crate) fn clear(&mut self) {
        self.eobs.clear();
        self.coefs.clear();
        self.rows.clear();
    }
}
