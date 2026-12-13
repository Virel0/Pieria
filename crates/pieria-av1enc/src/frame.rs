//! A frame being encoded: its source and reconstructed planes, what each 4 × 4 block of it was
//! coded with, and the `BlockDecoded` flags of the superblock in hand, kept exactly as a
//! decoder keeps them, since intra prediction reads all three.

use crate::plane::Plane;

/// A superblock's side in 4 × 4 blocks (`use_128x128_superblock` is 0).
pub(crate) const SB4: usize = 16;

/// A motion vector, row then column, in eighths of a luma sample (`Mv[ 0 ]`).
pub(crate) type Mv = [i32; 2];

/// `allow_high_precision_mv` of every inter frame: motion vectors are in quarter samples.
pub(crate) const ALLOW_HIGH_PRECISION_MV: bool = false;

/// The inter modes (6.10.22's `YMode` values past the intra modes).
pub(crate) mod inter_mode {
    /// `NEARESTMV`: the first candidate of the motion vector stack.
    pub(crate) const NEARESTMV: u8 = 14;
    /// `NEARMV`: a later candidate.
    pub(crate) const NEARMV: u8 = 15;
    /// `GLOBALMV`: the global motion, here always none.
    pub(crate) const GLOBALMV: u8 = 16;
    /// `NEWMV`: a candidate plus a coded difference.
    pub(crate) const NEWMV: u8 = 17;
}

/// How an inter block predicts: from `LAST_FRAME`, one motion vector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Inter {
    /// `YMode`, one of [`inter_mode`].
    pub(crate) mode: u8,
    /// `RefMvIdx`: the stack entry `NEARMV` and `NEWMV` start from.
    pub(crate) ref_mv_idx: usize,
    /// `Mv[ 0 ]`.
    pub(crate) mv: Mv,
}

/// The coding decisions of one block: a square of `4 << bsl` luma samples at 4 × 4 block row
/// `r`, column `c`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Block {
    /// `MiRow`.
    pub(crate) r: usize,
    /// `MiCol`.
    pub(crate) c: usize,
    /// `Mi_Width_Log2[ MiSize ]`: 1 for 8 × 8 up to 4 for 64 × 64.
    pub(crate) bsl: u32,
    /// `YMode`: an intra mode, or the inter mode of an inter block.
    pub(crate) y_mode: u8,
    /// `UVMode` of an intra block.
    pub(crate) uv_mode: u8,
    /// The luma transform type.
    pub(crate) tx_type: u8,
    /// `skip`: no plane has a coefficient.
    pub(crate) skip: bool,
    /// The quantized coefficients of each plane's one transform block, by rows.
    pub(crate) levels: [Vec<i32>; 3],
    /// The prediction of an inter block; none for an intra block.
    pub(crate) inter: Option<Inter>,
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

/// What one 4 × 4 block was coded with: `MiSizes`, `YModes`, `Skips`, `IsInters` (with
/// `RefFrames[ 0 ]` `LAST_FRAME` for an inter block, `INTRA_FRAME` otherwise, and
/// `RefFrames[ 1 ]` always `NONE`), `Mvs[ 0 ]`, and whether it has been coded yet in this
/// frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    /// `Mi_Width_Log2[ MiSizes[ r ][ c ] ]` (square blocks only).
    pub(crate) size: u8,
    /// `YModes[ r ][ c ]`.
    pub(crate) y_mode: u8,
    /// `Skips[ r ][ c ]`.
    pub(crate) skip: bool,
    /// `IsInters[ r ][ c ]`.
    pub(crate) inter: bool,
    /// `Mvs[ r ][ c ][ 0 ]`, of an inter block.
    pub(crate) mv: Mv,
    /// Whether the block was coded before the one in hand (`RefFrames[ r ][ c ][ 0 ]` "has been
    /// written for this frame").
    pub(crate) written: bool,
}

/// What the blocks decoded so far were coded with, per 4 × 4 block.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid {
    cols: usize,
    rows: usize,
    entries: Vec<Entry>,
}

impl Grid {
    /// An empty grid of `cols` × `rows` 4 × 4 blocks.
    pub(crate) fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            rows,
            entries: vec![Entry::default(); cols * rows],
        }
    }

    /// `MiCols` and `MiRows`.
    pub(crate) fn dims(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// The entry at `r`, `c`; an empty one outside the grid.
    pub(crate) fn entry(&self, r: usize, c: usize) -> Entry {
        if r < self.rows && c < self.cols {
            self.entries
                .get(r * self.cols + c)
                .copied()
                .unwrap_or_default()
        } else {
            Entry::default()
        }
    }

    /// `Mi_Width_Log2[ MiSizes[ r ][ c ] ]` (square blocks only).
    pub(crate) fn size(&self, r: usize, c: usize) -> u8 {
        self.entry(r, c).size
    }

    /// `YModes[ r ][ c ]`.
    pub(crate) fn y_mode(&self, r: usize, c: usize) -> u8 {
        self.entry(r, c).y_mode
    }

    /// `Skips[ r ][ c ]`.
    pub(crate) fn skip(&self, r: usize, c: usize) -> bool {
        self.entry(r, c).skip
    }

    /// Records `block` over the 4 × 4 blocks it covers inside the frame.
    pub(crate) fn store(&mut self, block: &Block) {
        let entry = Entry {
            size: block.bsl as u8,
            y_mode: block.y_mode,
            skip: block.skip,
            inter: block.inter.is_some(),
            mv: block.inter.map_or([0, 0], |i| i.mv),
            written: true,
        };
        self.fill(block.r, block.c, 1 << block.bsl, entry);
    }

    /// Sets the square of `n` 4 × 4 blocks at `r`, `c` (inside the frame) to `entry`.
    pub(crate) fn fill(&mut self, r: usize, c: usize, n: usize, entry: Entry) {
        for r in r..(r + n).min(self.rows) {
            for c in c..(c + n).min(self.cols) {
                if let Some(e) = self.entries.get_mut(r * self.cols + c) {
                    *e = entry;
                }
            }
        }
    }

    /// The entries of the square of `n` 4 × 4 blocks at `r`, `c`, to put back later.
    pub(crate) fn save(&self, r: usize, c: usize, n: usize) -> Vec<Entry> {
        let mut out = Vec::with_capacity(n * n);
        for r in r..(r + n).min(self.rows) {
            for c in c..(c + n).min(self.cols) {
                out.push(self.entry(r, c));
            }
        }
        out
    }

    /// Puts back what [`Grid::save`] took for the same square.
    pub(crate) fn restore(&mut self, r: usize, c: usize, n: usize, saved: &[Entry]) {
        let mut entries = saved.iter();
        for r in r..(r + n).min(self.rows) {
            for c in c..(c + n).min(self.cols) {
                if let (Some(&e), Some(d)) =
                    (entries.next(), self.entries.get_mut(r * self.cols + c))
                {
                    *d = e;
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
