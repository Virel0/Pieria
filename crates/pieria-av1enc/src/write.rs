//! Writing a tile: the partition (5.11.4), each block's mode info (5.11.6: intra frame mode
//! info, or for inter frames that of `inter`) and its residual (5.11.34), from the decisions
//! of the search, with the contexts of 8.3.2.

mod inter;
mod refs;
pub(crate) mod row;

use std::ops::Range;

use pieria_core::Error;

use crate::cdef::Choices;
use crate::cdf::{Cdfs, at};
use crate::coeffs::{Coded, Contexts, Frame, write as write_coeffs};
use crate::deblock::Area;
use crate::ec::{Sink, SymbolWriter};
use crate::frame::{Block, Grid, Node, ROWS_ABOVE, TileRect};
use crate::restore::code::{Refs, coefficients, unit_symbol};
use crate::restore::{Restoration, kind, units_of_superblock};
use crate::tables::{INTRA_MODE_CONTEXT, chroma_tx_type, mode};

/// `PARTITION_SPLIT` (6.10.4).
const PARTITION_SPLIT: usize = 3;

/// The symbols of one tile, or of one of its superblock rows ([`row`]), given to `W`: the
/// arithmetic coder, or a list for it to code later.
pub(crate) struct TileWriter<'a, W = SymbolWriter> {
    w: W,
    cdfs: Cdfs,
    ctx: Contexts,
    grid: &'a Grid,
    frame: Frame,
    /// Whether this is an inter frame.
    inter: bool,
    /// Whether its blocks may predict from a frame shown after it, alone or with the one
    /// before (`reference_select`).
    two: bool,
    /// `skip_mode_present`.
    skip_mode: bool,
    /// Which 4 × 4 blocks were written in skip mode, as `new_mvs` is laid out; empty until
    /// one is.
    skip_modes: Vec<bool>,
    /// The tile's bounds.
    tile: TileRect,
    /// The 4 × 4 block rows this writer writes: the tile's, or one superblock row's, the
    /// rows of the tile above it then being written already.
    rows: Range<usize>,
    /// Which 4 × 4 blocks of `rows` are written so far, by rows.
    done: Vec<bool>,
    /// Which 4 × 4 blocks, searched without a mode, were written as `NEWMV`, by rows from
    /// [`TileWriter::new_top`] to the end of `rows`; empty until one is.
    new_mvs: Vec<bool>,
    /// With CDEF: `cdef_bits` and each 64 × 64 block's `cdef_idx`.
    cdef: Option<(u8, &'a Choices)>,
    /// Whether the superblock in hand has coded its `cdef_idx`.
    cdef_coded: bool,
    /// With loop restoration: every unit's filter, and the frame they lie in.
    lr: Option<(&'a Restoration, Area)>,
    /// `RefLrWiener` and `RefSgrXqd` of each plane.
    lr_refs: [Refs; 3],
}

impl<'a> TileWriter<'a> {
    /// A writer for a tile covering the whole frame, whose blocks `grid` describes, of at most
    /// `budget` bytes, of an inter frame if `inter`, starting from the default CDFs.
    #[cfg(test)]
    pub(crate) fn new(grid: &'a Grid, frame: Frame, budget: usize, inter: bool) -> Self {
        let tile = TileRect::whole(frame.mi_cols, frame.mi_rows);
        Self::of_tile(grid, frame, (tile, Cdfs::new(frame.qindex)), budget, inter)
    }

    /// A writer for `tile`, whose blocks `grid` describes, starting from `cdfs`, of at most
    /// `budget` bytes, of an inter frame if `inter`.
    pub(crate) fn of_tile(
        grid: &'a Grid,
        frame: Frame,
        (tile, cdfs): (TileRect, Cdfs),
        budget: usize,
        inter: bool,
    ) -> Self {
        let (rows, w) = (
            tile.row_start..tile.row_end,
            SymbolWriter::new(true, budget),
        );
        Self::over(grid, frame, (tile, rows), (w, cdfs), inter)
    }

    /// The tile's bytes and the CDFs it ended with, or none if the bytes would be more than
    /// the budget.
    pub(crate) fn finish(self) -> Option<(Vec<u8>, Cdfs)> {
        let cdfs = self.cdfs;
        self.w.finish().map(|bytes| (bytes, cdfs))
    }
}

impl<'a, W: Sink> TileWriter<'a, W> {
    /// A writer for `rows` of `tile`, whose blocks `grid` describes, giving its symbols to
    /// `w` with `cdfs`, of an inter frame if `inter`.
    fn over(
        grid: &'a Grid,
        frame: Frame,
        (tile, rows): (TileRect, Range<usize>),
        (w, cdfs): (W, Cdfs),
        inter: bool,
    ) -> Self {
        let across = tile.col_end - tile.col_start;
        Self {
            w,
            cdfs,
            ctx: Contexts::new(frame.mi_cols, frame.mi_rows),
            grid,
            frame,
            inter,
            two: false,
            skip_mode: false,
            skip_modes: Vec::new(),
            tile,
            done: vec![false; across * rows.len()],
            rows,
            new_mvs: Vec::new(),
            cdef: None,
            cdef_coded: false,
            lr: None,
            lr_refs: Default::default(),
        }
    }

    /// The writer for a frame with loop restoration, of `area`.
    pub(crate) fn with_restoration(mut self, lr: &'a Restoration, area: Area) -> Self {
        self.lr = Some((lr, area));
        self
    }

    /// The writer for a frame whose header says `order` of its references.
    pub(crate) fn with_order(mut self, order: Option<&crate::order::Order>) -> Self {
        self.two = order.is_some_and(|order| order.two);
        self.skip_mode = order.is_some_and(|order| order.two && order.skip_mode);
        self
    }

    /// The writer for a frame with CDEF: `cdef_bits` and each 64 × 64 block's `cdef_idx`.
    pub(crate) fn with_cdef(mut self, bits: u8, choices: &'a Choices) -> Self {
        self.cdef = Some((bits, choices));
        self
    }

    /// `clear_left_context( )`, at the start of a superblock row.
    pub(crate) fn new_row(&mut self) {
        self.ctx.clear_left();
    }

    /// Writes the superblock at `r`, `c`, partitioned as `node`.
    pub(crate) fn superblock(&mut self, node: &Node, r: usize, c: usize) -> Result<(), Error> {
        // clear_cdef( r, c ).
        self.cdef_coded = false;
        self.restoration_units(r, c)?;
        self.partition(node, r, c, 4)
    }

    /// `read_lr( r, c, BLOCK_64X64 )`: the filters of the units whose coding falls to the
    /// superblock at `r`, `c`.
    fn restoration_units(&mut self, r: usize, c: usize) -> Result<(), Error> {
        let Some((lr, area)) = self.lr else {
            return Ok(());
        };
        for (plane, (&frame_kind, refs)) in lr.kind.iter().zip(&mut self.lr_refs).enumerate() {
            if frame_kind == kind::NONE {
                continue;
            }
            for (row, col) in units_of_superblock(lr.unit_size(plane), area, plane, r, c) {
                let unit = lr.unit(plane, area, row, col);
                let cdf: &mut [u16] = match frame_kind {
                    kind::WIENER => &mut self.cdfs.use_wiener,
                    kind::SGRPROJ => &mut self.cdfs.use_sgrproj,
                    _ => &mut self.cdfs.restoration_type,
                };
                self.w.symbol(unit_symbol(frame_kind, unit), cdf);
                coefficients(&mut self.w, unit, plane > 0, refs);
            }
        }
        Ok(())
    }

    /// The first 4 × 4 block row `new_mvs` holds: the first of `rows`, or with rows of the
    /// tile above them, as many of those as the motion vector stack reads.
    fn new_top(&self) -> usize {
        let above = self.rows.start.saturating_sub(ROWS_ABOVE);
        above.max(self.tile.row_start)
    }

    /// Whether the 4 × 4 block at `r`, `c`, searched without a mode, was written as `NEWMV`.
    fn coded_new(&self, r: usize, c: usize) -> bool {
        let t = self.tile;
        let w = t.col_end - t.col_start;
        t.inside(r as isize, c as isize)
            && r >= self.new_top()
            && self
                .new_mvs
                .get((r - self.new_top()) * w + c - t.col_start)
                .copied()
                .unwrap_or(false)
    }

    /// `new_mvs`, with room for every row it holds.
    fn new_mvs_mut(&mut self) -> &mut Vec<bool> {
        if self.new_mvs.is_empty() {
            let across = self.tile.col_end - self.tile.col_start;
            self.new_mvs = vec![false; across * (self.rows.end - self.new_top())];
        }
        &mut self.new_mvs
    }

    /// Records that block `b`, searched without a mode, is written as `NEWMV`.
    fn mark_new(&mut self, b: &Block) {
        let t = self.tile;
        let (w, n) = (t.col_end - t.col_start, 1usize << b.bsl);
        let top = self.new_top();
        let flags = self.new_mvs_mut();
        for row in b.r..(b.r + n).min(t.row_end) {
            let from = (row - top) * w + b.c - t.col_start;
            let flags = flags.iter_mut().skip(from);
            flags.take(n.min(t.col_end - b.c)).for_each(|f| *f = true);
        }
    }

    /// Whether the 4 × 4 block at `r`, `c` of the tile has been written: every one of the
    /// tile's rows above this writer's is.
    fn written(&self, r: usize, c: usize) -> bool {
        let t = self.tile;
        let w = t.col_end - t.col_start;
        if !self.tile.inside(r as isize, c as isize) {
            return false;
        }
        if r < self.rows.start {
            return true;
        }
        let at = (r - self.rows.start) * w + c - t.col_start;
        self.done.get(at).copied().unwrap_or(false)
    }

    fn partition(&mut self, node: &Node, r: usize, c: usize, bsl: u32) -> Result<(), Error> {
        let (rows, cols) = (self.frame.mi_rows, self.frame.mi_cols);
        if r >= rows || c >= cols {
            return Ok(());
        }
        let half = 1usize << (bsl - 1);
        let has_rows = r + half < rows;
        let has_cols = c + half < cols;
        let split = matches!(node, Node::Split(_));
        let (avail_u, avail_l) = (r > self.tile.row_start, c > self.tile.col_start);
        let above = avail_u && u32::from(self.grid.size(r - 1, c)) < bsl;
        let left = avail_l && u32::from(self.grid.size(r, c - 1)) < bsl;
        let ctx = usize::from(left) * 2 + usize::from(above);
        if has_rows && has_cols {
            let symbol = if split { PARTITION_SPLIT } else { 0 };
            let cdf = partition_cdf(&mut self.cdfs, bsl, ctx)?;
            self.w.symbol(symbol, cdf);
        } else if has_cols || has_rows {
            // split_or_horz (or split_or_vert): a split, at the odds of the partitions that
            // split the square's top half (or left half), from the partition CDF (8.3.2).
            let p = partition_cdf(&mut self.cdfs, bsl, ctx)?;
            self.w.edge_split(p, has_cols);
        }
        match node {
            Node::Split(quarters) => {
                let [a, b, d, e] = quarters.as_ref();
                self.partition(a, r, c, bsl - 1)?;
                self.partition(b, r, c + half, bsl - 1)?;
                self.partition(d, r + half, c, bsl - 1)?;
                self.partition(e, r + half, c + half, bsl - 1)
            }
            Node::Block(block) => self.block(block),
            Node::Outside => Ok(()),
        }
    }

    /// `decode_block( )`: the mode info, then the residual.
    fn block(&mut self, b: &Block) -> Result<(), Error> {
        let (r, c) = (b.r, b.c);
        // read_skip( ), whose context is the same in every frame.
        let skip_ctx = usize::from(r > self.tile.row_start && self.grid.skip(r - 1, c))
            + usize::from(c > self.tile.col_start && self.grid.skip(r, c - 1));
        let skip_mode = self.skip_mode && self.in_skip_mode(b);
        if self.skip_mode {
            let ctx = usize::from(r > self.tile.row_start && self.skip_moded(r - 1, c))
                + usize::from(c > self.tile.col_start && self.skip_moded(r, c - 1));
            let cdf = at(&mut self.cdfs.inter.skip_mode, ctx, 3)?;
            self.w.symbol(usize::from(skip_mode), cdf);
        }
        if skip_mode {
            self.mark_skip_mode(b);
        } else {
            self.w
                .symbol(usize::from(b.skip), at(&mut self.cdfs.skip, skip_ctx, 3)?);
        }
        // read_cdef( ): the superblock's set, at its first block that isn't skipped.
        if let Some((bits, choices)) = self.cdef
            && !b.skip
            && !self.cdef_coded
        {
            let idx = u32::try_from(choices.at(r, c)).unwrap_or(0);
            self.w.literal(u32::from(bits), idx);
            self.cdef_coded = true;
        }
        if skip_mode {
            // Nothing more: both frames, moved as the stack's first entry says.
        } else if self.inter {
            self.inter_frame_mode_info(b)?;
        } else {
            self.intra_frame_modes(b)?;
        }
        self.residual(b)?;
        let n = 1usize << b.bsl;
        let t = self.tile;
        let w = t.col_end - t.col_start;
        for row in r..(r + n).min(t.row_end) {
            let from = (row - self.rows.start) * w + c - t.col_start;
            for flag in self.done.iter_mut().skip(from).take(n.min(t.col_end - c)) {
                *flag = true;
            }
        }
        Ok(())
    }

    /// The modes of `intra_frame_mode_info( )` after `skip`.
    fn intra_frame_modes(&mut self, b: &Block) -> Result<(), Error> {
        let (r, c) = (b.r, b.c);
        let context =
            |m: u8| usize::from(INTRA_MODE_CONTEXT.get(usize::from(m)).copied().unwrap_or(0));
        let above = context(if r > self.tile.row_start {
            self.grid.y_mode(r - 1, c)
        } else {
            mode::DC
        });
        let left = context(if c > self.tile.col_start {
            self.grid.y_mode(r, c - 1)
        } else {
            mode::DC
        });
        let cdf = at(&mut self.cdfs.y_mode, above * 5 + left, 14)?;
        self.w.symbol(usize::from(b.y_mode), cdf);
        self.chroma_modes(b)
    }

    /// `angle_delta_y`, then `uv_mode` and `angle_delta_uv`.
    fn chroma_modes(&mut self, b: &Block) -> Result<(), Error> {
        self.angle_delta(b.y_mode)?;
        // Chroma from luma is allowed for blocks up to 32 × 32, and never chosen here.
        let cdf = at(&mut self.cdfs.uv_mode_cfl, usize::from(b.y_mode), 15)?;
        self.w.symbol(usize::from(b.uv_mode), cdf);
        self.angle_delta(b.uv_mode)
    }

    /// `residual( )`: one transform block per plane, the size of the block (`TX_MODE_LARGEST`),
    /// for a block that isn't skipped.
    fn residual(&mut self, b: &Block) -> Result<(), Error> {
        let (r, c) = (b.r, b.c);
        if b.skip {
            self.ctx.reset_block(r, c, 1 << b.bsl);
            return Ok(());
        }
        let tx = b.bsl as usize;
        let luma_coded = b.levels.first().is_some_and(|l| l.iter().any(|&x| x != 0));
        let chroma_kind = chroma_tx_type(b, tx - 1, luma_coded);
        for (plane, levels) in b.levels.iter().enumerate() {
            let coded = Coded {
                plane,
                x4: if plane == 0 { c } else { c >> 1 },
                y4: if plane == 0 { r } else { r >> 1 },
                tx: if plane == 0 { tx } else { tx - 1 },
                kind: if plane == 0 { b.tx_type } else { chroma_kind },
                y_mode: b.y_mode,
                inter: b.inter.is_some(),
                levels,
            };
            write_coeffs(
                &mut self.w,
                &mut self.cdfs,
                &mut self.ctx,
                self.frame,
                &coded,
            )?;
        }
        Ok(())
    }

    /// `angle_delta_y` or `angle_delta_uv` of a directional mode: always no delta.
    fn angle_delta(&mut self, m: u8) -> Result<(), Error> {
        if mode::directional(m) {
            let cdf = at(&mut self.cdfs.angle_delta, usize::from(m - mode::V), 8)?;
            self.w.symbol(3, cdf);
        }
        Ok(())
    }
}

/// The partition CDF of a square `4 << bsl` samples wide, in context `ctx`.
fn partition_cdf(cdfs: &mut Cdfs, bsl: u32, ctx: usize) -> Result<&mut [u16], Error> {
    match bsl {
        1 => at(&mut cdfs.partition_8, ctx, 5),
        2 => at(&mut cdfs.partition_16, ctx, 11),
        3 => at(&mut cdfs.partition_32, ctx, 11),
        _ => at(&mut cdfs.partition_64, ctx, 11),
    }
}
