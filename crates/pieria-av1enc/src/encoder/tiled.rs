//! A frame's tiles: each searched on its own, as a decoder decodes it, then each written with
//! its own arithmetic coder from the frame's CDFs, and the tiles put into tile group OBUs.

use pieria_core::Error;

use crate::cdf::Cdfs;
use crate::coeffs::Frame;
use crate::deblock::Area;
use crate::forward::Forward;
use crate::frame::{FrameState, Grid, Node, TileRect};
use crate::inter::Reference;
use crate::obu::{self, Header, kind};
use crate::plane::Plane;
use crate::preset::Effort;
use crate::tiles::{Layout, size_bytes, tile_group};
use crate::tools::Filters;
use crate::write::TileWriter;

use super::apart::Apart;
use super::wavefront::Wave;

/// A superblock row of a tile, searched: its superblocks' partitions in coding order, and
/// its band of the reconstruction and grid to put into the frame's.
pub(super) struct Row {
    /// Its first 4 × 4 block row.
    pub(super) r: usize,
    /// Each superblock's 4 × 4 block row and column, and its partition.
    pub(super) nodes: Vec<(usize, usize, Node)>,
    /// The row's band of the reconstruction.
    pub(super) recon: [Plane; 3],
    /// The row's band of the grid.
    pub(super) grid: Grid,
}

/// A tile, searched: each superblock's 4 × 4 block row and column, and its partition, in
/// coding order.
pub(super) type Searched = Vec<(usize, usize, Node)>;

/// A tile, written: its bytes and the CDFs it ended with; none past the frame's bound.
pub(super) type Written = Option<(Vec<u8>, Cdfs)>;

/// Searches and reconstructs every tile of `frame` as `layout` splits it, on up to `threads`
/// threads, trying what `effort` says, in tile order.
pub(super) fn search(
    frame: &mut FrameState,
    (layout, threads, effort): (&Layout, usize, Effort),
    forward: &Forward,
    coefficients: bool,
    reference: Option<&Reference<'_>>,
) -> Vec<Searched> {
    let tiles: Vec<TileRect> = (0..layout.count()).map(|n| layout.rect(n)).collect();
    if let Some(reference) = reference.filter(|_| effort.fast) {
        let apart = Apart {
            forward,
            coefficients,
            reference,
            effort,
        };
        return apart.search(frame, &tiles, threads);
    }
    let wave = Wave {
        frame,
        forward,
        coefficients,
        reference,
        effort,
    };
    let rows = wave.search(&tiles, threads);
    for row in rows.iter().flatten() {
        frame.merge(row.r, &row.recon, &row.grid);
    }
    let nodes = |tile: Vec<Row>| tile.into_iter().flat_map(|row| row.nodes).collect();
    rows.into_iter().map(nodes).collect()
}

/// What writing a frame's tiles needs.
pub(super) struct Coding<'a> {
    /// The frame, every block decided and the in-loop filters applied.
    pub(super) frame: &'a FrameState,
    /// How it is split into tiles.
    pub(super) layout: &'a Layout,
    /// The in-loop filters' parameters.
    pub(super) filters: &'a Filters,
    /// The CDFs each tile starts from.
    pub(super) cdfs: &'a Cdfs,
    /// The most bytes the frame's OBUs may take.
    pub(super) bound: usize,
    /// `DeltaQUDc` and `DeltaQUAc`.
    pub(super) chroma_delta: i32,
    /// An inter frame, not a key frame.
    pub(super) inter: bool,
    /// Whether the frame loaded its CDFs from the frame before.
    pub(super) carried: bool,
    /// How many threads write the tiles.
    pub(super) threads: usize,
}

impl Coding<'_> {
    /// The frame's OBUs (a frame OBU, or a frame header OBU and its tile group OBUs) for the
    /// tiles `searched`, and the CDFs the frame saves: those its context update tile ended
    /// with. None if the OBUs would be more than the bound.
    pub(super) fn write(&self, searched: &[Searched]) -> Result<Option<(Vec<u8>, Cdfs)>, Error> {
        // On several threads the tiles' symbols are found by all of them and coded as they
        // come (`symbols`); one thread, or a frame whose threads stopped, writes each tile
        // straight through. The bytes are the same.
        let written = match self.threads {
            0 | 1 => None,
            _ => self.in_two_steps(searched),
        };
        let written = match written {
            Some(tiles) => tiles,
            None => {
                let tiles = searched.iter().enumerate();
                let tiles: Vec<_> = tiles
                    .map(|(n, tile)| self.write_tile(self.layout.rect(n), tile))
                    .collect::<Result<_, _>>()?;
                // Two steps give up only where writing straight through fails too, so tests
                // can't pass on the straight writer alone.
                debug_assert!(
                    self.threads < 2,
                    "two steps stopped short of a frame written through"
                );
                tiles
            }
        };
        Ok(self.assemble(written))
    }

    /// The frame's OBUs for the tiles `written`, and the CDFs the frame saves, as
    /// [`Coding::write`] gives them.
    pub(super) fn assemble(&self, written: Vec<Written>) -> Option<(Vec<u8>, Cdfs)> {
        // Each tile offers its ending CDFs, so only the update tile's stay.
        let mut update = Update::default();
        let mut tiles = Vec::with_capacity(written.len());
        for (n, tile) in written.into_iter().enumerate() {
            let (bytes, cdfs) = tile?;
            update.offer(n, bytes.len(), self.layout.carry.then_some(cdfs));
            tiles.push(bytes);
        }
        let (update, ended) = update.finish();
        let size_bytes = size_bytes(self.layout, &tiles)?;
        let header = Header {
            base_q_idx: self.frame.qindex,
            chroma_delta: self.chroma_delta,
            inter: self.inter,
            filters: self.filters,
            layout: self.layout,
            context_update_tile_id: update,
            tile_size_bytes: size_bytes,
            primary_ref: self.carried,
        };
        let out = self.obus(&header, &tiles, size_bytes);
        if out.len() > self.bound {
            return None;
        }
        // Without the frame end update, the frame saves the CDFs it started from.
        Some((out, ended.unwrap_or_else(|| self.cdfs.clone())))
    }

    /// Writes the superblocks of `tile` as `searched` decided them; none past the bound.
    fn write_tile(&self, tile: TileRect, searched: &Searched) -> Result<Written, Error> {
        let frame = self.frame;
        let coded = Frame {
            mi_cols: frame.mi_cols,
            mi_rows: frame.mi_rows,
            qindex: frame.qindex,
        };
        let start = (tile, self.cdfs.clone());
        let mut writer = TileWriter::of_tile(&frame.grid, coded, start, self.bound, self.inter)
            .with_order(self.filters.order.as_ref());
        if let Some((cdef, choices)) = &self.filters.cdef {
            writer = writer.with_cdef(cdef.bits, choices);
        }
        if let Some(lr) = &self.filters.lr {
            writer = writer.with_restoration(lr, Area::of(frame));
        }
        for (r, c, node) in searched {
            if *c == tile.col_start {
                writer.new_row();
            }
            writer.superblock(node, *r, *c)?;
        }
        Ok(writer.finish())
    }

    /// The frame's OBUs: the header and every tile in a frame OBU, or with several tile
    /// groups a frame header OBU and a tile group OBU for each.
    fn obus(&self, header: &Header<'_>, tiles: &[Vec<u8>], size_bytes: usize) -> Vec<u8> {
        let mut w = obu::frame_header(header);
        let groups = self.layout.groups();
        let mut out = Vec::new();
        match groups {
            [one] => {
                w.byte_alignment();
                let mut payload = w.into_bytes();
                tile_group(self.layout, *one, tiles, size_bytes, &mut payload);
                obu::obu(kind::FRAME, &payload, &mut out);
            }
            _ => {
                w.trailing_bits();
                obu::obu(kind::FRAME_HEADER, &w.into_bytes(), &mut out);
                for &group in groups {
                    let mut payload = Vec::new();
                    tile_group(self.layout, group, tiles, size_bytes, &mut payload);
                    obu::obu(kind::TILE_GROUP, &payload, &mut out);
                }
            }
        }
        out
    }
}

/// The context update tile among the tiles written so far, and the CDFs it ended with: the
/// tile of most bytes, which adapted its CDFs to the most symbols, the first such on a tie.
/// Only its CDFs are kept, not every tile's.
#[derive(Debug, Default)]
struct Update {
    /// Its bytes, its number and its CDFs (none if they don't carry).
    best: Option<(usize, usize, Option<Cdfs>)>,
}

impl Update {
    /// Tile `n`, of `len` bytes, ended with `cdfs`.
    fn offer(&mut self, n: usize, len: usize, cdfs: Option<Cdfs>) {
        let key = |len: usize, n: usize| (len, std::cmp::Reverse(n));
        if self
            .best
            .as_ref()
            .is_none_or(|&(l, m, _)| key(len, n) > key(l, m))
        {
            self.best = Some((len, n, cdfs));
        }
    }

    /// `context_update_tile_id` and the CDFs its tile ended with.
    fn finish(self) -> (usize, Option<Cdfs>) {
        self.best.map_or((0, None), |(_, n, cdfs)| (n, cdfs))
    }
}

#[cfg(test)]
mod tests;
