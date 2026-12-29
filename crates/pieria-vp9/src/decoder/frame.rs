//! Decoding one frame: its probabilities set up (7.2) and changed by its compressed header,
//! its tiles read, the probabilities adapted (8.4), and its blocks reconstructed and
//! filtered.

use std::sync::Arc;

use pieria_core::{Error, Limits};
use pieria_headers::vp9::{Decode, FrameHeader, SWITCHABLE};

use super::coded::{Coded, Reader};
use super::job::{Job, Symbols};
use super::{Decoder, Last, Pools, Stored};
use crate::adapt::{Adapted, adapt_coefs, adapt_modes};
use crate::boolean::{Bits, BoolDecoder};
use crate::compressed::{self, TX_MODE_SELECT};
use crate::grid::{Grid, Motion, tile_offset};
use crate::picture::{Pool, Sample, Shared};
use crate::probs::{Counts, Probs};
use crate::tape::Tape;
use crate::tile::tokens::TokenCache;
use crate::tile::{Above, Block, FrameCtx, Left, Tile};
use crate::tools::Tool;

/// A kind of sample a frame is kept in.
pub(crate) trait Kept: Sample {
    /// The picture of `stored`, if it is of this kind.
    fn picture(stored: &Stored) -> Option<&Shared<Self>>;
    /// `picture`, to keep.
    fn store(picture: Shared<Self>) -> Stored;
    /// The pool of buffers of this kind of sample.
    fn pool(pools: &Pools) -> &Pool<Self>;
}

impl Kept for u8 {
    fn picture(stored: &Stored) -> Option<&Shared<Self>> {
        match stored {
            Stored::Low(picture) => Some(picture),
            Stored::High(_) => None,
        }
    }

    fn store(picture: Shared<Self>) -> Stored {
        Stored::Low(picture)
    }

    fn pool(pools: &Pools) -> &Pool<Self> {
        &pools.bytes
    }
}

impl Kept for u16 {
    fn picture(stored: &Stored) -> Option<&Shared<Self>> {
        match stored {
            Stored::High(picture) => Some(picture),
            Stored::Low(_) => None,
        }
    }

    fn store(picture: Shared<Self>) -> Stored {
        Stored::High(picture)
    }

    fn pool(pools: &Pools) -> &Pool<Self> {
        &pools.words
    }
}

/// Where a frame's symbols come from: its bytes, or in tests a writer that chooses them.
pub(crate) trait Source {
    /// What reads them.
    type Bits: Bits;
    /// The compressed header's.
    fn compressed(&mut self) -> Result<Self::Bits, Error>;
    /// The next tile's, `last` saying it is the frame's last; none for a tile without
    /// blocks, when `empty`.
    fn tile(&mut self, last: bool, empty: bool) -> Result<Option<Self::Bits>, Error>;
    /// The tiles' bytes, if that is where they come from: another thread may then read them.
    fn data(&self) -> Option<&[u8]> {
        None
    }
    /// Takes back what read a compressed header or a tile.
    fn finish(&mut self, _bits: Self::Bits) {}
}

/// A frame's bytes after its uncompressed header.
pub(crate) struct FromData<'a> {
    pub(crate) compressed: &'a [u8],
    pub(crate) tiles: &'a [u8],
}

impl<'a> Source for FromData<'a> {
    type Bits = BoolDecoder<'a>;

    fn compressed(&mut self) -> Result<Self::Bits, Error> {
        BoolDecoder::new(self.compressed)
    }

    fn tile(&mut self, last: bool, empty: bool) -> Result<Option<Self::Bits>, Error> {
        let tile = self.cut(last)?;
        if empty {
            return Ok(None);
        }
        BoolDecoder::new(tile).map(Some)
    }

    fn data(&self) -> Option<&[u8]> {
        Some(self.tiles)
    }
}

impl<'a> FromData<'a> {
    /// The next tile's bytes, `last` saying it is the frame's last.
    pub(super) fn cut(&mut self, last: bool) -> Result<&'a [u8], Error> {
        if last {
            return Ok(self.tiles);
        }
        let cut = self.tiles.split_at_checked(4).and_then(|(size, after)| {
            let size = u32::from_be_bytes(<[u8; 4]>::try_from(size).ok()?);
            after.split_at_checked(size as usize)
        });
        let Some((tile, after)) = cut else {
            return Err(Error::Truncated { at: 0 });
        };
        self.tiles = after;
        Ok(tile)
    }
}

/// What reading a tile column gives: what read each of its tiles, to take back, what was
/// counted, and how many tiles ran past their data.
type Column<D> = Result<(Vec<Option<D>>, Box<Counts>, u64), Error>;

/// Reads the tiles of one tile column, one for each tile row, from top to bottom.
fn read_column<D: Bits>(
    f: &FrameCtx<'_>,
    cells: &mut crate::grid::Column,
    tiles: Vec<Option<D>>,
    limits: &Limits,
) -> (Tape, Column<D>) {
    let rows_log2 = u32::from(f.hdr.tile_rows_log2);
    let mut counts = Box::<Counts>::default();
    let mut tape = Tape::default();
    let mut above = Above::new(cells.end - cells.start, f.sub_x);
    let mut cache = TokenCache::default();
    let mut done = Vec::new();
    let mut overrun = 0;
    let mut failed = None;
    for (tile_row, d) in tiles.into_iter().enumerate() {
        let (Some(d), None) = (d, &failed) else {
            done.push(None);
            continue;
        };
        let rows = (
            tile_offset(tile_row, f.mi_rows, rows_log2),
            tile_offset(tile_row + 1, f.mi_rows, rows_log2),
        );
        let mut tile = Tile {
            f,
            d,
            cells: &mut *cells,
            counts: &mut counts,
            tape: &mut tape,
            above: &mut above,
            left: Left::default(),
            b: Block::default(),
            cache: &mut cache,
        };
        match tile.decode(rows, limits) {
            Ok(past) => overrun += u64::from(past),
            Err(e) => failed = Some(e),
        }
        done.push(Some(tile.d));
    }
    let result = match failed {
        Some(e) => Err(e),
        None => Ok((done, counts, overrun)),
    };
    (tape, result)
}

/// `decode_tiles( )` (6.4): the tape of each tile column, and what was counted. The tiles
/// whose symbols ran past their data are added to `overrun`. With `threads`, each tile
/// column is read on a thread of its own, as nothing a tile reads lies in another column.
fn read_tiles<S: Source>(
    f: &FrameCtx<'_>,
    grid: &mut Grid,
    source: &mut S,
    limits: &Limits,
    (overrun, threads): (&mut u64, bool),
) -> Result<(Vec<Tape>, Box<Counts>), Error>
where
    S::Bits: Send,
{
    let rows_log2 = u32::from(f.hdr.tile_rows_log2);
    let tile_rows = 1usize << rows_log2;
    let tile_cols = grid.columns.len();
    // What reads each tile, by column: the tiles come a row of them after another.
    let mut tiles: Vec<Vec<Option<S::Bits>>> = (0..tile_cols).map(|_| Vec::new()).collect();
    for tile_row in 0..tile_rows {
        let none = tile_offset(tile_row, f.mi_rows, rows_log2)
            == tile_offset(tile_row + 1, f.mi_rows, rows_log2);
        for (i, (cells, tiles)) in grid.columns.iter().zip(&mut tiles).enumerate() {
            let last = tile_row == tile_rows - 1 && i == tile_cols - 1;
            tiles.push(source.tile(last, none || cells.start == cells.end)?);
        }
    }
    let columns = grid.columns.iter_mut().zip(tiles);
    let read: Vec<(Tape, Column<S::Bits>)> = if threads && tile_cols > 1 {
        std::thread::scope(|scope| {
            // The first column on this thread, once the others' threads are started, so
            // that all of them are read at once.
            let mut columns = columns;
            let first = columns.next();
            let mut handles = Vec::new();
            for (cells, tiles) in columns {
                let work = move || read_column(f, cells, tiles, limits);
                handles.push(std::thread::Builder::new().spawn_scoped(scope, work));
            }
            let here = first.map(|(cells, tiles)| read_column(f, cells, tiles, limits));
            let joined = handles
                .into_iter()
                .map(|handle| match handle.map(|h| h.join()) {
                    Ok(Ok(read)) => read,
                    _ => (Tape::default(), Err(Error::Thread)),
                });
            here.into_iter().chain(joined).collect()
        })
    } else {
        columns
            .map(|(cells, tiles)| read_column(f, cells, tiles, limits))
            .collect()
    };
    let mut counts = Box::<Counts>::default();
    let mut tapes = Vec::new();
    let mut done = Vec::new();
    let mut failed = None;
    for (tape, column) in read {
        tapes.push(tape);
        match column {
            Ok((bits, counted, past)) => {
                counts.add(&counted);
                *overrun += past;
                done.push(bits.into_iter());
            }
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    // Each tile's reader goes back in the order the tiles came in.
    for _ in 0..tile_rows {
        for column in &mut done {
            if let Some(Some(bits)) = column.next() {
                source.finish(bits);
            }
        }
    }
    match failed {
        Some(e) => Err(e),
        None => Ok((tapes, counts)),
    }
}

/// Which of the frames `held` the frame `h` is predicted from are of another size.
fn scaled<T: Kept>(h: &FrameHeader, held: &[Option<Arc<Stored>>; 3]) -> [bool; 3] {
    let sizes = held.each_ref().map(|r| r.as_deref().and_then(T::picture));
    sizes.map(|p| p.is_some_and(|p| p.size != h.size.map(|s| s as usize)) && !h.intra())
}

impl Decoder {
    /// Decodes the frame `data` with the headers `h` into the slot `place` names.
    pub(super) fn decode(
        &mut self,
        data: &[u8],
        h: &FrameHeader,
        place: &Decode,
    ) -> Result<(), Error> {
        if h.color.subsampling != [true, true] {
            return Err(Error::Unsupported {
                at: 0,
                what: "VP9 chroma other than 4:2:0",
            });
        }
        let start = h.uncompressed_size as usize;
        let end = start + usize::from(h.compressed_size);
        let truncated = Error::Truncated {
            at: data.len() as u64,
        };
        let source = &mut FromData {
            compressed: data.get(start..end).ok_or(truncated)?,
            tiles: data.get(end..).unwrap_or_default(),
        };
        let held: [Option<Arc<Stored>>; 3] = std::array::from_fn(|i| {
            let slot = (*place.pictures.get(usize::from(*h.ref_frame_idx.get(i)?))?)?;
            self.slots.get(usize::from(slot))?.clone()
        });
        let stored = self.decode_from(source, h, held)?;
        if let Some(slot) = self.slots.get_mut(usize::from(place.slot)) {
            *slot = Some(stored);
        }
        Ok(())
    }

    /// Sets the frame contexts and the segmentation map up for the frame `h` (7.2, 7.2.6):
    /// whether the frame is of the size of the one before.
    fn set_up(&mut self, h: &FrameHeader) -> Result<bool, Error> {
        let same = self.last.size == Some(h.size);
        let [cols, rows] = h.mi_size().map(|s| s as usize);
        if !same {
            let cells = self.limits.elements(cols as u64 * rows as u64, 0)?;
            self.segments.clear();
            self.segments.resize(cells, 0);
        }
        if h.intra() || h.error_resilient_mode {
            self.segments.fill(0);
            if h.key_frame || h.error_resilient_mode || h.reset_frame_context == 3 {
                self.contexts = Default::default();
            } else if h.reset_frame_context == 2
                && let Some(context) = self
                    .contexts
                    .get_mut(usize::from(h.coded_frame_context_idx))
            {
                *context = Probs::default();
            }
        }
        Ok(same)
    }

    /// Keeps the segmentation map of the frame `h` with the blocks `grid`, if it has one coded.
    fn keep_segments(&mut self, h: &FrameHeader, grid: &Grid) {
        if !(h.segmentation.enabled && h.segmentation.update_map) {
            return;
        }
        for (row, ids) in self.segments.chunks_exact_mut(grid.cols.max(1)).enumerate() {
            for (col, id) in ids.iter_mut().enumerate() {
                *id = grid.get(row, col).map_or(0, |mi| mi.segment_id);
            }
        }
    }

    /// The probability adaptation of `refresh_probs( )` (6.1.2) for the frame `h`, read with
    /// `probs` and the modes `tx_mode`.
    fn refresh(&mut self, h: &FrameHeader, mut probs: Probs, counts: &Counts, tx_mode: u8) {
        let Some(saved) = self.contexts.get_mut(usize::from(h.frame_context_idx)) else {
            return;
        };
        if !h.error_resilient_mode && !h.frame_parallel_decoding_mode {
            probs.load(saved);
            adapt_coefs(&mut probs, counts, !h.intra() && self.last.key);
            if !h.intra() {
                probs.load2(saved);
                let frame = Adapted {
                    switchable: h.interpolation_filter == SWITCHABLE,
                    tx_select: tx_mode == TX_MODE_SELECT,
                    high_precision: h.allow_high_precision_mv,
                };
                adapt_modes(&mut probs, counts, frame);
            }
        }
        if h.refresh_frame_context {
            *saved = probs;
        }
    }

    /// Decodes the frame `h` describes from the symbols of `source`, predicting from the
    /// frames `held`, those `LAST_FRAME` to `ALTREF_FRAME` name.
    pub(crate) fn decode_from<S: Source>(
        &mut self,
        source: &mut S,
        h: &FrameHeader,
        held: [Option<Arc<Stored>>; 3],
    ) -> Result<Arc<Stored>, Error>
    where
        S::Bits: Send,
    {
        if h.color.bit_depth == 8 {
            self.decode_as::<u8, S>(source, h, held)
        } else {
            self.decode_as::<u16, S>(source, h, held)
        }
    }

    /// [`Decoder::decode_from`] in samples of `T`.
    fn decode_as<T: Kept, S: Source>(
        &mut self,
        source: &mut S,
        h: &FrameHeader,
        held: [Option<Arc<Stored>>; 3],
    ) -> Result<Arc<Stored>, Error>
    where
        S::Bits: Send,
    {
        let same = self.set_up(h)?;
        let size = h.size.map(|s| s as usize);
        let [mi_cols, mi_rows] = h.mi_size().map(|s| s as usize);
        let context = usize::from(h.frame_context_idx);
        let mut probs = self.contexts.get(context).cloned().unwrap_or_default();
        let mut bits = source.compressed()?;
        let modes = compressed::read(&mut bits, h, &mut probs);
        source.finish(bits);
        let modes = modes?;
        self.tools.frame(h, modes);
        self.tools.hit_if(
            !same && !h.key_frame && self.last.size.is_some(),
            Tool::SizeChanged,
        );
        let use_prev = same && self.last.shown && !h.error_resilient_mode && !h.intra();
        let prev = self.last.motion.clone().filter(|_| use_prev);
        let prev = prev.filter(|prev| prev.size == [mi_rows, mi_cols]);
        self.tools.hit_if(prev.is_some(), Tool::PreviousMvs);
        let motion = Arc::new(Motion::new([mi_rows, mi_cols]));
        let adapts = !h.error_resilient_mode && !h.frame_parallel_decoding_mode;
        let scaled = scaled::<T>(h, &held);
        self.tools
            .hit_if(scaled.contains(&true), Tool::ScaledReference);
        let apart = source.data().filter(|_| !adapts && !h.segmentation.enabled);
        // Read apart, a frame's blocks are held a row of superblocks at a time.
        let held_rows = if apart.is_some() { 8 } else { mi_rows };
        let shape = ([mi_cols, mi_rows], u32::from(h.tile_cols_log2));
        let mut grid = Grid::new(held_rows, shape.0, shape.1, &self.limits)?;
        let symbols = if let Some(data) = apart {
            let from = (prev, Arc::clone(&motion));
            let to = (&self.limits, &self.counted);
            let coded = Coded::new(data, h, &grid, (modes, probs.clone()), from, to)?;
            self.refresh(h, probs, &Counts::default(), modes.tx_mode);
            Symbols::Unread(Box::new(Reader {
                h: h.clone(),
                coded: Box::new(coded),
                grid,
                scaled,
                rows: self.pools.rows.clone(),
            }))
        } else {
            let size = [mi_rows, mi_cols];
            let prev = (prev.as_deref(), self.segments.as_slice());
            let f = FrameCtx::new(h, (modes, &probs), size, prev);
            let threads = (&mut self.stats.overrun_tiles, self.workers.is_some());
            let (tapes, counts) = read_tiles(&f, &mut grid, source, &self.limits, threads)?;
            self.refresh(h, probs, &counts, modes.tx_mode);
            self.keep_segments(h, &grid);
            for sb_row in 0..mi_rows.div_ceil(8) {
                motion.give(sb_row, &grid);
            }
            self.tools.blocks(h, &grid, scaled);
            Symbols::Read(grid, tapes)
        };
        let depth = u32::from(h.color.bit_depth);
        let pool = T::pool(&self.pools);
        let shared = Shared::holding(self.luma_only, size, [1, 1], depth, (&self.limits, pool))?;
        let out = Arc::new(T::store(shared));
        let job = Job {
            h: h.clone(),
            symbols,
            held,
            out: Arc::clone(&out),
        };
        match &self.workers {
            Some(workers) => workers.queue.push(job, workers.most),
            None => job.run(),
        }
        self.last = Last {
            size: Some(h.size),
            shown: h.show_frame,
            key: h.key_frame,
            motion: Some(motion),
        };
        Ok(out)
    }
}
