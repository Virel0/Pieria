//! A frame's tiles: each searched on its own, as a decoder decodes it, then each written with
//! its own arithmetic coder from the frame's CDFs, and the tiles put into tile group OBUs.

use pieria_core::Error;

use crate::cdf::Cdfs;
use crate::coeffs::Frame;
use crate::deblock::Area;
use crate::forward::Forward;
use crate::frame::{FrameState, Grid, Node, SB4, TileRect};
use crate::inter::Reference;
use crate::obu::{self, Header, kind};
use crate::plane::Plane;
use crate::search::Search;
use crate::tiles::{Layout, size_bytes, tile_group};
use crate::tools::Filters;
use crate::write::TileWriter;

/// A tile, searched: its superblocks' partitions in coding order, and its reconstruction and
/// grid to put into the frame's.
pub(super) struct Searched {
    /// Each superblock's 4 × 4 block row and column, and its partition.
    pub(super) nodes: Vec<(usize, usize, Node)>,
    /// The tile's part of the reconstruction.
    pub(super) recon: [Plane; 3],
    /// The tile's part of the grid.
    pub(super) grid: Grid,
}

/// Searches and reconstructs every tile of `frame` as `layout` splits it, in tile order.
pub(super) fn search(
    frame: &FrameState,
    layout: &Layout,
    forward: &Forward,
    coefficients: bool,
    reference: Option<&Reference<'_>>,
) -> Vec<Searched> {
    (0..layout.count())
        .map(|n| search_tile(frame, layout.rect(n), forward, coefficients, reference))
        .collect()
}

/// Searches and reconstructs `tile` of `frame`, superblock by superblock in raster order.
fn search_tile(
    frame: &FrameState,
    tile: TileRect,
    forward: &Forward,
    coefficients: bool,
    reference: Option<&Reference<'_>>,
) -> Searched {
    let mut search = Search::new(frame.tile(tile), forward, coefficients, reference);
    let mut nodes = Vec::new();
    for r in (tile.row_start..tile.row_end).step_by(SB4) {
        for c in (tile.col_start..tile.col_end).step_by(SB4) {
            nodes.push((r, c, search.superblock(r, c)));
        }
    }
    let state = search.finish();
    Searched {
        nodes,
        recon: state.recon,
        grid: state.grid,
    }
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
    /// An inter frame, not a key frame.
    pub(super) inter: bool,
    /// Whether the frame loaded its CDFs from the frame before.
    pub(super) carried: bool,
}

impl Coding<'_> {
    /// The frame's OBUs (a frame OBU, or a frame header OBU and its tile group OBUs) for the
    /// tiles `searched`, and the CDFs the frame saves: those its context update tile ended
    /// with. None if the OBUs would be more than the bound.
    pub(super) fn write(&self, searched: &[Searched]) -> Result<Option<(Vec<u8>, Cdfs)>, Error> {
        let mut tiles = Vec::with_capacity(searched.len());
        let mut update = Update::default();
        for (n, tile) in searched.iter().enumerate() {
            let Some((bytes, cdfs)) = self.write_tile(self.layout.rect(n), tile)? else {
                return Ok(None);
            };
            update.offer(n, bytes.len(), self.layout.carry.then_some(cdfs));
            tiles.push(bytes);
        }
        let (update, ended) = update.finish();
        let Some(size_bytes) = size_bytes(self.layout, &tiles) else {
            return Ok(None);
        };
        let header = Header {
            base_q_idx: self.frame.qindex,
            inter: self.inter,
            filters: self.filters,
            layout: self.layout,
            context_update_tile_id: update,
            tile_size_bytes: size_bytes,
            primary_ref: self.carried,
        };
        let out = self.obus(&header, &tiles, size_bytes);
        if out.len() > self.bound {
            return Ok(None);
        }
        // Without the frame end update, the frame saves the CDFs it started from.
        Ok(Some((out, ended.unwrap_or_else(|| self.cdfs.clone()))))
    }

    /// Writes the superblocks of `tile` as `searched` decided them; none past the bound.
    fn write_tile(
        &self,
        tile: TileRect,
        searched: &Searched,
    ) -> Result<Option<(Vec<u8>, Cdfs)>, Error> {
        let frame = self.frame;
        let coded = Frame {
            mi_cols: frame.mi_cols,
            mi_rows: frame.mi_rows,
            qindex: frame.qindex,
        };
        let start = (tile, self.cdfs.clone());
        let mut writer = TileWriter::of_tile(&frame.grid, coded, start, self.bound, self.inter);
        if let Some((cdef, choices)) = &self.filters.cdef {
            writer = writer.with_cdef(cdef.bits, choices);
        }
        if let Some(lr) = &self.filters.lr {
            writer = writer.with_restoration(lr, Area::of(frame));
        }
        for (r, c, node) in &searched.nodes {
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
