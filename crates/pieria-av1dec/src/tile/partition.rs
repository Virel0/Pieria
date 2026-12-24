//! `decode_partition` (5.11.4): how a superblock splits into blocks.

use pieria_av1_tables::PARTITION_SUBSIZE;

use super::Tile;
use crate::cdf::{
    PARTITION_W8, PARTITION_W16, PARTITION_W32, PARTITION_W64, PARTITION_W128, Table,
};
use crate::consts::{block, bw4, mi_height_log2, mi_width_log2, partition as p};
use crate::ec::Symbols;
use crate::tools::Tool;
use crate::util::{at, idx};

/// `Partition_Subsize[ partition ][ size ]`.
fn subsize(partition: usize, size: usize) -> usize {
    idx(&PARTITION_SUBSIZE, partition * 22 + size)
}

/// The tools a partition type counts as.
const TOOLS: [Tool; 10] = [
    Tool::PartitionNone,
    Tool::PartitionHorz,
    Tool::PartitionVert,
    Tool::PartitionSplit,
    Tool::PartitionHorzA,
    Tool::PartitionHorzB,
    Tool::PartitionVertA,
    Tool::PartitionVertB,
    Tool::PartitionHorz4,
    Tool::PartitionVert4,
];

impl<S: Symbols> Tile<'_, S> {
    /// The CDF array `partition` is read with for a block of `size`, and the context.
    fn partition_cdf(&self, row: usize, col: usize, size: usize) -> (Table, usize) {
        let bsl = mi_width_log2(size);
        let avail_u = self.is_inside(row as i64 - 1, col as i64);
        let avail_l = self.is_inside(row as i64, col as i64 - 1);
        let above = avail_u && mi_width_log2(usize::from(self.mi(row - 1, col).size)) < bsl;
        let left = avail_l && mi_height_log2(usize::from(self.mi(row, col - 1).size)) < bsl;
        let table = match bsl {
            1 => PARTITION_W8,
            2 => PARTITION_W16,
            3 => PARTITION_W32,
            4 => PARTITION_W64,
            _ => PARTITION_W128,
        };
        (table, usize::from(left) * 2 + usize::from(above))
    }

    /// `split_or_horz` or `split_or_vert` (8.3.2): a split against the partition `other`
    /// (`PARTITION_HORZ` or `PARTITION_VERT`), read with a CDF gathered from `partition`'s.
    fn split_or(&mut self, row: usize, col: usize, size: usize, other: usize) -> bool {
        let (table, ctx) = self.partition_cdf(row, col, size);
        let cdf = self.cdf.peek(table, ctx);
        // The probability of each partition type that splits the block the way `other`
        // doesn't.
        let prob = |i: usize| {
            let below = if i == 0 { 0 } else { at(cdf, i - 1) };
            i32::from(at(cdf, i)) - i32::from(below)
        };
        let kinds: [usize; 5] = if other == p::HORZ {
            [p::VERT, p::SPLIT, p::HORZ_A, p::VERT_A, p::VERT_B]
        } else {
            [p::HORZ, p::SPLIT, p::HORZ_A, p::HORZ_B, p::VERT_A]
        };
        let mut psum: i32 = kinds.iter().map(|&k| prob(k)).sum();
        if size != block::B128X128 {
            psum += prob(if other == p::HORZ {
                p::VERT_4
            } else {
                p::HORZ_4
            });
        }
        let mut cdf = [(32768 - psum).clamp(0, 32768) as u16, 32768, 0];
        // The gathered CDF is made anew each time, so adapting it changes nothing kept.
        self.sym.symbol(&mut cdf) == 1
    }

    /// `decode_partition( r, c, bSize )`.
    pub(crate) fn decode_partition(&mut self, row: usize, col: usize, size: usize) {
        if row >= self.f.mi_rows || col >= self.f.mi_cols {
            return;
        }
        let half = bw4(size) >> 1;
        let quarter = half >> 1;
        let has_rows = row + half < self.f.mi_rows;
        let has_cols = col + half < self.f.mi_cols;
        let partition = if size < block::B8X8 {
            p::NONE
        } else if has_rows && has_cols {
            let (table, ctx) = self.partition_cdf(row, col, size);
            self.read(table, ctx)
        } else {
            self.to.tools.hit(Tool::PartitionAtEdge);
            if has_cols {
                if self.split_or(row, col, size, p::HORZ) {
                    p::SPLIT
                } else {
                    p::HORZ
                }
            } else if has_rows {
                if self.split_or(row, col, size, p::VERT) {
                    p::SPLIT
                } else {
                    p::VERT
                }
            } else {
                p::SPLIT
            }
        };
        if let Some(&tool) = TOOLS.get(partition) {
            self.to.tools.hit(tool);
        }
        let sub = subsize(partition, size);
        let split = subsize(p::SPLIT, size);
        if sub == block::INVALID {
            return;
        }
        let (r, c) = (row, col);
        match partition {
            p::NONE => self.block(r, c, sub),
            p::HORZ => {
                self.block(r, c, sub);
                if has_rows {
                    self.block(r + half, c, sub);
                }
            }
            p::VERT => {
                self.block(r, c, sub);
                if has_cols {
                    self.block(r, c + half, sub);
                }
            }
            p::SPLIT => {
                self.decode_partition(r, c, sub);
                self.decode_partition(r, c + half, sub);
                self.decode_partition(r + half, c, sub);
                self.decode_partition(r + half, c + half, sub);
            }
            p::HORZ_A => {
                self.block(r, c, split);
                self.block(r, c + half, split);
                self.block(r + half, c, sub);
            }
            p::HORZ_B => {
                self.block(r, c, sub);
                self.block(r + half, c, split);
                self.block(r + half, c + half, split);
            }
            p::VERT_A => {
                self.block(r, c, split);
                self.block(r + half, c, split);
                self.block(r, c + half, sub);
            }
            p::VERT_B => {
                self.block(r, c, sub);
                self.block(r, c + half, split);
                self.block(r + half, c + half, split);
            }
            p::HORZ_4 => {
                for i in 0..4 {
                    if i < 3 || r + quarter * 3 < self.f.mi_rows {
                        self.block(r + quarter * i, c, sub);
                    }
                }
            }
            _ => {
                for i in 0..4 {
                    if i < 3 || c + quarter * 3 < self.f.mi_cols {
                        self.block(r, c + quarter * i, sub);
                    }
                }
            }
        }
    }
}
