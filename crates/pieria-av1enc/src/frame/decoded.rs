//! The `BlockDecoded` flags of the superblock in hand, kept exactly as a decoder keeps
//! them, since intra prediction reads them.

use super::{SB4, TileRect};

/// `BlockDecoded[ plane ][ y ][ x ]` for `y` and `x` from -1 to 16, of the superblock in hand.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Decoded([[[bool; SB4 + 2]; SB4 + 2]; 3]);

impl Default for Decoded {
    fn default() -> Self {
        Self([[[false; SB4 + 2]; SB4 + 2]; 3])
    }
}

impl Decoded {
    /// The flag at `y`, `x` of `plane`; false outside the array.
    pub(crate) fn get(&self, plane: usize, y: isize, x: isize) -> bool {
        let (Ok(y), Ok(x)) = (usize::try_from(y + 1), usize::try_from(x + 1)) else {
            return false;
        };
        self.0
            .get(plane)
            .and_then(|p| p.get(y))
            .and_then(|row| row.get(x))
            .copied()
            .unwrap_or(false)
    }

    /// Sets the flag at `y`, `x` of `plane` to `value`.
    pub(crate) fn set(&mut self, plane: usize, y: isize, x: isize, value: bool) {
        let (Ok(y), Ok(x)) = (usize::try_from(y + 1), usize::try_from(x + 1)) else {
            return;
        };
        if let Some(flag) = self
            .0
            .get_mut(plane)
            .and_then(|p| p.get_mut(y))
            .and_then(|row| row.get_mut(x))
        {
            *flag = value;
        }
    }

    /// `clear_block_decoded_flags( r, c, sbSize4 )` (5.11.3) for the superblock at `r`, `c`
    /// of `tile`, 4:2:0.
    pub(crate) fn clear(&mut self, r: usize, c: usize, tile: TileRect) {
        for plane in 0..3 {
            let sub = usize::from(plane > 0);
            let width4 = ((tile.col_end - c) >> sub) as isize;
            let height4 = ((tile.row_end - r) >> sub) as isize;
            let last = (SB4 >> sub) as isize;
            for y in -1..=last {
                for x in -1..=last {
                    let value = (y < 0 && x < width4) || (x < 0 && y < height4);
                    self.set(plane, y, x, value);
                }
            }
            self.set(plane, last, -1, false);
        }
    }
}
