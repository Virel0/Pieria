//! A frame being encoded: its source and reconstructed planes, what each 4 × 4 block of it was
//! coded with, and the `BlockDecoded` flags of the superblock in hand, kept exactly as a
//! decoder keeps them, since intra prediction reads all three.

use crate::plane::Plane;

/// A superblock's side in 4 × 4 blocks (`use_128x128_superblock` is 0).
pub(crate) const SB4: usize = 16;

/// The coding decisions of one block: a square of `4 << bsl` luma samples at 4 × 4 block row
/// `r`, column `c`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Block {
    /// `MiRow`.
    pub(crate) r: usize,
    /// `MiCol`.
    pub(crate) c: usize,
    /// `Mi_Width_Log2[ MiSize ]`: 1 for 8 × 8 up to 3 for 32 × 32.
    pub(crate) bsl: u32,
    /// `YMode`.
    pub(crate) y_mode: u8,
    /// `UVMode`.
    pub(crate) uv_mode: u8,
    /// The luma transform type.
    pub(crate) tx_type: u8,
    /// `skip`: no plane has a coefficient.
    pub(crate) skip: bool,
    /// The quantized coefficients of each plane's one transform block, by rows.
    pub(crate) levels: [Vec<i32>; 3],
}

/// A partition of a square: one block, four quarters, or nothing (outside the frame).
#[derive(Debug, Clone)]
pub(crate) enum Node {
    /// `PARTITION_NONE`.
    Block(Box<Block>),
    /// `PARTITION_SPLIT`, the quarters in decoding order.
    Split(Box<[Node; 4]>),
    /// A square that starts past the frame's last row or column.
    Outside,
}

/// What the blocks decoded so far were coded with, per 4 × 4 block (`MiSizes`, `YModes`,
/// `Skips`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid {
    cols: usize,
    rows: usize,
    size: Vec<u8>,
    y_mode: Vec<u8>,
    skip: Vec<bool>,
}

impl Grid {
    /// An empty grid of `cols` × `rows` 4 × 4 blocks.
    pub(crate) fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            rows,
            size: vec![0; cols * rows],
            y_mode: vec![0; cols * rows],
            skip: vec![false; cols * rows],
        }
    }

    fn index(&self, r: usize, c: usize) -> Option<usize> {
        (r < self.rows && c < self.cols).then_some(r * self.cols + c)
    }

    /// `Mi_Width_Log2[ MiSizes[ r ][ c ] ]` (square blocks only).
    pub(crate) fn size(&self, r: usize, c: usize) -> u8 {
        self.index(r, c)
            .and_then(|i| self.size.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// `YModes[ r ][ c ]`.
    pub(crate) fn y_mode(&self, r: usize, c: usize) -> u8 {
        self.index(r, c)
            .and_then(|i| self.y_mode.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// `Skips[ r ][ c ]`.
    pub(crate) fn skip(&self, r: usize, c: usize) -> bool {
        self.index(r, c)
            .and_then(|i| self.skip.get(i))
            .copied()
            .unwrap_or(false)
    }

    /// Records `block` over the 4 × 4 blocks it covers inside the frame.
    pub(crate) fn store(&mut self, block: &Block) {
        let n = 1usize << block.bsl;
        for r in block.r..(block.r + n).min(self.rows) {
            for c in block.c..(block.c + n).min(self.cols) {
                let i = r * self.cols + c;
                if let (Some(s), Some(m), Some(k)) = (
                    self.size.get_mut(i),
                    self.y_mode.get_mut(i),
                    self.skip.get_mut(i),
                ) {
                    (*s, *m, *k) = (block.bsl as u8, block.y_mode, block.skip);
                }
            }
        }
    }

    /// The entries of the square of `n` 4 × 4 blocks at `r`, `c`, to put back later.
    pub(crate) fn save(&self, r: usize, c: usize, n: usize) -> Vec<(u8, u8, bool)> {
        let mut out = Vec::with_capacity(n * n);
        for r in r..(r + n).min(self.rows) {
            for c in c..(c + n).min(self.cols) {
                let i = r * self.cols + c;
                out.push((
                    self.size.get(i).copied().unwrap_or(0),
                    self.y_mode.get(i).copied().unwrap_or(0),
                    self.skip.get(i).copied().unwrap_or(false),
                ));
            }
        }
        out
    }

    /// Puts back what [`Grid::save`] took for the same square.
    pub(crate) fn restore(&mut self, r: usize, c: usize, n: usize, saved: &[(u8, u8, bool)]) {
        let mut entries = saved.iter();
        for r in r..(r + n).min(self.rows) {
            for c in c..(c + n).min(self.cols) {
                let i = r * self.cols + c;
                if let (Some(&(s, m, k)), Some(ds), Some(dm), Some(dk)) = (
                    entries.next(),
                    self.size.get_mut(i),
                    self.y_mode.get_mut(i),
                    self.skip.get_mut(i),
                ) {
                    (*ds, *dm, *dk) = (s, m, k);
                }
            }
        }
    }
}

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

    /// `clear_block_decoded_flags( r, c, sbSize4 )` (5.11.3) for a frame of one tile of
    /// `mi_cols` × `mi_rows` 4 × 4 blocks, 4:2:0.
    pub(crate) fn clear(&mut self, r: usize, c: usize, mi_cols: usize, mi_rows: usize) {
        for plane in 0..3 {
            let sub = usize::from(plane > 0);
            let width4 = ((mi_cols - c) >> sub) as isize;
            let height4 = ((mi_rows - r) >> sub) as isize;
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

/// The source and reconstruction of a frame, and its coding state so far.
#[derive(Debug, Clone)]
pub(crate) struct FrameState {
    /// `BitDepth`.
    pub(crate) bit_depth: u8,
    /// `base_q_idx`.
    pub(crate) qindex: u8,
    /// The frame's size in luma samples.
    pub(crate) width: usize,
    /// See `width`.
    pub(crate) height: usize,
    /// `MiCols`.
    pub(crate) mi_cols: usize,
    /// `MiRows`.
    pub(crate) mi_rows: usize,
    /// The pictures to code, extended past their edges by repeating the last sample.
    pub(crate) source: [Plane; 3],
    /// `CurrFrame`.
    pub(crate) recon: [Plane; 3],
    /// What each 4 × 4 block was coded with.
    pub(crate) grid: Grid,
    /// `BlockDecoded`.
    pub(crate) decoded: Decoded,
}

impl FrameState {
    /// The visible size of `plane`: the frame's, or half of it rounded up for chroma.
    pub(crate) fn visible(&self, plane: usize) -> (usize, usize) {
        if plane == 0 {
            (self.width, self.height)
        } else {
            (self.width.div_ceil(2), self.height.div_ceil(2))
        }
    }
}
