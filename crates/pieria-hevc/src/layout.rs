//! How a picture is laid out in coding tree blocks and tiles (ITU-T H.265, 6.5.1 and 6.5.2):
//! the conversions between raster and tile scan, each block's tile, and the z-scan order
//! addresses that say which neighbours are decoded before a block (6.4.1).

use pieria_core::{Error, Limits};
use pieria_headers::hevc::{Pps, Sps};

/// A picture's layout under one sequence and picture parameter set.
#[derive(Debug, Clone, Default)]
pub(crate) struct Layout {
    /// `CtbLog2SizeY`.
    pub(crate) ctb_log2: u32,
    /// The picture's size in luma samples.
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Its size in coding tree blocks.
    pub(crate) ctbs_wide: usize,
    pub(crate) ctbs_high: usize,
    /// `CtbAddrRsToTs` and `CtbAddrTsToRs`.
    pub(crate) rs_to_ts: Vec<u32>,
    pub(crate) ts_to_rs: Vec<u32>,
    /// `TileId` by raster address.
    pub(crate) tile: Vec<u16>,
    /// For each block by raster address, whether it is the first of its tile, and whether it
    /// is the first of a row of blocks of its tile.
    pub(crate) starts_tile: Vec<bool>,
    pub(crate) starts_row: Vec<bool>,
}

/// The place of each 4x4 block of a 64x64 block in z-scan order, by `y << 4 | x`.
const fn z_order() -> [u8; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (x, y) = (i & 15, i >> 4);
        let mut z = 0;
        let mut bit = 0;
        while bit < 4 {
            z |= ((x >> bit) & 1) << (2 * bit) | ((y >> bit) & 1) << (2 * bit + 1);
            bit += 1;
        }
        #[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
        {
            table[i] = z as u8;
        }
        i += 1;
    }
    table
}

static Z_ORDER: [u8; 256] = z_order();

impl Layout {
    /// The layout of pictures under `sps` and `pps`, within `limits`.
    pub(crate) fn new(sps: &Sps, pps: &Pps, limits: &Limits) -> Result<Self, Error> {
        let (wide, high) = (sps.pic_width_in_ctbs(), sps.pic_height_in_ctbs());
        let count = limits.elements(u64::from(wide) * u64::from(high), 0)?;
        limits.allocation(count as u64 * 12, 0)?;
        let (columns, rows) = match &pps.tiles {
            Some(t) => (t.column_widths(sps), t.row_heights(sps)),
            None => (vec![wide], vec![high]),
        };
        let bounds = |spans: &[u32]| {
            let mut at = 0;
            let mut out = vec![0];
            for s in spans {
                at += s;
                out.push(at);
            }
            out
        };
        let (col_bd, row_bd) = (bounds(&columns), bounds(&rows));
        let mut l = Self {
            ctb_log2: sps.ctb_log2_size(),
            width: sps.pic_width_in_luma_samples as usize,
            height: sps.pic_height_in_luma_samples as usize,
            ctbs_wide: wide as usize,
            ctbs_high: high as usize,
            rs_to_ts: vec![0; count],
            ts_to_rs: vec![0; count],
            tile: vec![0; count],
            starts_tile: vec![false; count],
            starts_row: vec![false; count],
        };
        let mut ts = 0u32;
        let mut tile = 0u16;
        for row in row_bd.windows(2) {
            for col in col_bd.windows(2) {
                let (&[y0, y1], &[x0, x1]) = (row, col) else {
                    continue;
                };
                for y in y0..y1 {
                    for x in x0..x1 {
                        let rs = (y * wide + x) as usize;
                        l.put(rs, ts, tile, x == x0 && y == y0, x == x0);
                        ts += 1;
                    }
                }
                tile += 1;
            }
        }
        Ok(l)
    }

    fn put(&mut self, rs: usize, ts: u32, tile: u16, starts_tile: bool, starts_row: bool) {
        let entries = (
            self.rs_to_ts.get_mut(rs),
            self.ts_to_rs.get_mut(ts as usize),
            self.tile.get_mut(rs),
            self.starts_tile.get_mut(rs),
            self.starts_row.get_mut(rs),
        );
        if let (Some(a), Some(b), Some(c), Some(d), Some(e)) = entries {
            *a = ts;
            *b = rs as u32;
            *c = tile;
            *d = starts_tile;
            *e = starts_row;
        }
    }

    /// How many coding tree blocks a picture has.
    pub(crate) fn ctbs(&self) -> usize {
        self.rs_to_ts.len()
    }

    /// The raster address of the coding tree block holding luma sample (`x`, `y`).
    #[inline]
    pub(crate) fn ctb_at(&self, x: usize, y: usize) -> usize {
        (y >> self.ctb_log2) * self.ctbs_wide + (x >> self.ctb_log2)
    }

    /// Where luma sample (`x`, `y`)'s 4x4 block comes in decoding order: its coding tree
    /// block's address in tile scan, then its place in z-scan within it.
    #[cfg(test)]
    pub(crate) fn z(&self, x: usize, y: usize) -> u32 {
        self.tile_scan(self.ctb_at(x, y)) << 8 | u32::from(self.within(x, y))
    }

    /// The address in tile scan of the coding tree block at raster address `rs`.
    #[inline]
    pub(crate) fn tile_scan(&self, rs: usize) -> u32 {
        self.rs_to_ts.get(rs).copied().unwrap_or(0)
    }

    /// The place of luma sample (`x`, `y`)'s 4x4 block in its coding tree block's z-scan.
    #[inline]
    pub(crate) fn within(&self, x: usize, y: usize) -> u8 {
        let mask = (1usize << self.ctb_log2) - 1;
        let at = ((y & mask) >> 2) << 4 | (x & mask) >> 2;
        Z_ORDER.get(at).copied().unwrap_or(0)
    }

    /// The tile of the coding tree block at raster address `rs`.
    #[inline]
    pub(crate) fn tile_of(&self, rs: usize) -> u16 {
        self.tile.get(rs).copied().unwrap_or(u16::MAX)
    }
}

#[cfg(test)]
mod tests;
