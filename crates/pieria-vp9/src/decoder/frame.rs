//! Decoding one frame: its probabilities set up (7.2) and changed by its compressed header,
//! its tiles read, the probabilities adapted (8.4), and its blocks reconstructed and
//! filtered.

use std::sync::Arc;

use pieria_core::{Error, Limits};
use pieria_headers::vp9::{Decode, FrameHeader, SWITCHABLE, filter_levels};

use super::{Decoder, Last, Stored};
use crate::adapt::{Adapted, adapt_coefs, adapt_modes};
use crate::boolean::{Bits, BoolDecoder};
use crate::compressed::{self, TX_MODE_SELECT};
use crate::grid::{Grid, tile_offset};
use crate::inter::Scale;
use crate::loopfilter;
use crate::picture::{Picture, Sample};
use crate::probs::{Counts, Probs};
use crate::recon::{Recon, quantizers};
use crate::tape::Tape;
use crate::tile::{Above, Block, FrameCtx, Left, Tile};
use crate::tools::Tool;

/// A kind of sample a frame is kept in.
pub(crate) trait Kept: Sample {
    /// The picture of `stored`, if it is of this kind.
    fn picture(stored: &Stored) -> Option<&Picture<Self>>;
    /// `picture`, to keep.
    fn store(picture: Picture<Self>) -> Stored;
}

impl Kept for u8 {
    fn picture(stored: &Stored) -> Option<&Picture<Self>> {
        match stored {
            Stored::Low(picture) => Some(picture),
            Stored::High(_) => None,
        }
    }

    fn store(picture: Picture<Self>) -> Stored {
        Stored::Low(picture)
    }
}

impl Kept for u16 {
    fn picture(stored: &Stored) -> Option<&Picture<Self>> {
        match stored {
            Stored::High(picture) => Some(picture),
            Stored::Low(_) => None,
        }
    }

    fn store(picture: Picture<Self>) -> Stored {
        Stored::High(picture)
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
        let tile = if last {
            self.tiles
        } else {
            let cut = self.tiles.split_at_checked(4).and_then(|(size, after)| {
                let size = u32::from_be_bytes(<[u8; 4]>::try_from(size).ok()?);
                after.split_at_checked(size as usize)
            });
            let Some((tile, after)) = cut else {
                return Err(Error::Truncated { at: 0 });
            };
            self.tiles = after;
            tile
        };
        if empty {
            return Ok(None);
        }
        BoolDecoder::new(tile).map(Some)
    }
}

/// `decode_tiles( )` (6.4): the tape of each tile column, and what was counted. The tiles
/// whose symbols ran past their data are added to `overrun`.
fn read_tiles<S: Source>(
    f: &FrameCtx<'_>,
    grid: &mut Grid,
    source: &mut S,
    limits: &Limits,
    overrun: &mut u64,
) -> Result<(Vec<Tape>, Box<Counts>), Error> {
    let rows_log2 = u32::from(f.hdr.tile_rows_log2);
    let mut counts = Box::<Counts>::default();
    let mut tapes = vec![Tape::default(); grid.columns.len()];
    let widths = grid.columns.iter().map(|c| c.end - c.start);
    let mut aboves: Vec<Above> = widths.map(|w| Above::new(w, f.sub_x)).collect();
    let tile_rows = 1usize << rows_log2;
    let tile_cols = grid.columns.len();
    for tile_row in 0..tile_rows {
        let rows = (
            tile_offset(tile_row, f.mi_rows, rows_log2),
            tile_offset(tile_row + 1, f.mi_rows, rows_log2),
        );
        let columns = grid.columns.iter_mut().zip(&mut tapes).zip(&mut aboves);
        for (i, ((cells, tape), above)) in columns.enumerate() {
            let last = tile_row == tile_rows - 1 && i == tile_cols - 1;
            let empty = rows.0 == rows.1 || cells.start == cells.end;
            let Some(d) = source.tile(last, empty)? else {
                continue;
            };
            let mut tile = Tile {
                f,
                d,
                cells,
                counts: &mut counts,
                tape,
                above,
                left: Left::default(),
                b: Block::default(),
                limits,
                cache: Default::default(),
            };
            let read = tile.decode(rows);
            source.finish(tile.d);
            *overrun += u64::from(read?);
        }
    }
    Ok((tapes, counts))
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
            *slot = Some(Arc::new(stored));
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
    ) -> Result<Stored, Error> {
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
    ) -> Result<Stored, Error> {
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
        let prev = self.last.grid.clone().filter(|_| use_prev);
        let f = FrameCtx {
            hdr: h,
            modes,
            probs: &probs,
            mi_rows,
            mi_cols,
            sub_x: 1,
            sub_y: 1,
            bit_depth: u32::from(h.color.bit_depth),
            lossless: h.quantization.lossless(),
            prev: prev
                .as_deref()
                .filter(|g| g.rows == mi_rows && g.cols == mi_cols),
            prev_segments: &self.segments,
            levels: std::array::from_fn(|segment| filter_levels(h, segment)),
        };
        let mut grid = Grid::new(
            [mi_cols, mi_rows],
            u32::from(h.tile_cols_log2),
            &self.limits,
        )?;
        let overrun = &mut self.stats.overrun_tiles;
        let (tapes, counts) = read_tiles(&f, &mut grid, source, &self.limits, overrun)?;
        let lossless = f.lossless;
        self.tools.hit_if(f.prev.is_some(), Tool::PreviousMvs);
        self.refresh(h, probs, &counts, modes.tx_mode);
        if h.segmentation.enabled && h.segmentation.update_map {
            for (row, ids) in self.segments.chunks_exact_mut(mi_cols.max(1)).enumerate() {
                for (col, id) in ids.iter_mut().enumerate() {
                    *id = grid.get(row, col).map_or(0, |mi| mi.segment_id);
                }
            }
        }
        let mut cur = Picture::<T>::new(size, [1, 1], u32::from(h.color.bit_depth), &self.limits)?;
        let (scratch, block, second) = Recon::<T>::buffers();
        let mut recon = Recon {
            grid: &grid,
            lossless,
            refs: std::array::from_fn(|i| {
                let picture = T::picture(held.get(i)?.as_deref().filter(|_| !h.intra())?)?;
                Some((picture, Scale::between(size, picture.size)?))
            }),
            quant: quantizers(h),
            scratch,
            block,
            second,
        };
        let scaled = recon
            .refs
            .map(|r| r.is_some_and(|(picture, _)| picture.size != size));
        self.tools.blocks(h, &grid, scaled);
        let sb_rows = mi_rows.div_ceil(8);
        for sb_row in 0..sb_rows {
            for (column, tape) in grid.columns.iter().zip(&tapes) {
                recon.row(&mut cur, column, tape, sb_row);
            }
        }
        if h.loop_filter.level != 0 {
            let frame = loopfilter::Frame {
                grid: &grid,
                sharpness: h.loop_filter.sharpness,
            };
            loopfilter::filter_rows(frame, &mut cur, (0, sb_rows));
        }
        self.last = Last {
            size: Some(h.size),
            shown: h.show_frame,
            key: h.key_frame,
            grid: Some(Arc::new(grid)),
        };
        Ok(T::store(cur))
    }
}
