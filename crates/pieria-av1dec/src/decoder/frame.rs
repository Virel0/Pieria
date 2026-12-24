//! Decoding one frame: its picture and grids made, its tiles decoded each from its own
//! bytes, and what it leaves for the frames after it.

use pieria_av1_tables::quantizer_matrices;
use pieria_headers::av1::{self as headers, PRIMARY_REF_NONE, SequenceHeader};
use std::sync::Arc;

use super::filters::post_filter;
use super::{Decoder, Stored, check};
use crate::cdf::Cdfs;
use crate::consts::block;
use crate::ec::{Reader, Symbols};
use crate::error::DecodeError;
use crate::frame::{FrameCtx, Mi};
use crate::painter::{Painter, Workspace};
use crate::picture::{Image, Picture, of_either};
use crate::plane::{Grid, Sample};
use crate::restore::LrUnits;
use crate::tile::{Bounds, Scratch, Target, Tile};
use crate::tools::Tool;
use crate::util::at;

/// Where the symbols of a frame's tiles come from: the bytes of its temporal unit, or in
/// tests a writer that chooses them.
pub(crate) trait TileSource {
    /// What reads a tile's symbols.
    type Sym: Symbols;

    /// The symbols of tile `number`, `tile` saying where its bytes lie; `adapting` is whether
    /// its symbols adapt their CDFs.
    fn open(&mut self, number: usize, tile: &headers::Tile, adapting: bool) -> Self::Sym;

    /// Takes a decoded tile's symbols back, and says how its data ended.
    fn close(&mut self, number: usize, sym: Self::Sym) -> End;
}

/// How a tile's data ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// As the specification asks.
    Well,
    /// Within its bytes, but not with the padding the specification asks for: the tile is
    /// kept as decoded, and counted.
    Untidy,
    /// Past its bytes: the tile is damaged.
    Past,
}

/// The tiles of a temporal unit's bytes.
pub(crate) struct FromUnit<'a>(pub(crate) &'a [u8]);

impl<'a> TileSource for FromUnit<'a> {
    type Sym = Reader<'a>;

    fn open(&mut self, _number: usize, tile: &headers::Tile, adapting: bool) -> Reader<'a> {
        let data = self
            .0
            .get(tile.offset..tile.offset + tile.size)
            .unwrap_or_default();
        Reader::new(data, adapting)
    }

    fn close(&mut self, _number: usize, sym: Reader<'a>) -> End {
        if sym.ended_well() {
            End::Well
        } else if sym.ended_inside() {
            End::Untidy
        } else {
            End::Past
        }
    }
}

/// What a frame's tiles decode into: its picture, and the grids of what its blocks leave.
pub(super) struct Canvas {
    pub(super) picture: Image,
    pub(super) mi: Grid<Mi>,
    /// `cdef_idx` of each 64x64 block.
    pub(super) cdef_idx: Grid<i8>,
    pub(super) lr: LrUnits,
}

/// What is kept of the frame decoded into `canvas` under `f`, ending with `cdfs`.
fn store(f: &FrameCtx<'_>, canvas: Canvas, cdfs: Cdfs) -> Stored {
    let (rows, cols) = (f.mi_rows, f.mi_cols);
    let segmentation = &f.hdr.segmentation;
    let motion = f.save_motion(&canvas.mi);
    let segment_ids = if segmentation.segmentation_enabled && !segmentation.segmentation_update_map
    {
        f.prev_segments.map_or(vec![0; rows * cols], <[u8]>::to_vec)
    } else {
        let mut ids = Vec::with_capacity(rows * cols);
        for row in 0..rows {
            ids.extend((0..cols).map(|col| canvas.mi.get(col, row).segment_id));
        }
        ids
    };
    let size = &f.hdr.size;
    let picture = canvas.picture;
    Stored {
        picture,
        cdfs,
        size: [size.upscaled_width as usize, size.frame_height as usize],
        mi_rows: rows,
        mi_cols: cols,
        intra: f.hdr.is_intra(),
        order_hints: f.hdr.order_hints,
        motion,
        segment_ids,
    }
}

/// Conceals a damaged tile: its samples are taken from the same place in `last`, the frame
/// decoded before, if that has the frame's shape, and are mid-grey otherwise. Gives the
/// superblocks concealed.
fn conceal(picture: &mut Image, f: &FrameCtx<'_>, at: Bounds, last: Option<&Stored>) -> u64 {
    match (picture, last.map(|stored| &stored.picture)) {
        (Image::Bytes(to), Some(Image::Bytes(from))) => conceal_from(to, f, at, Some(from)),
        (Image::Words(to), Some(Image::Words(from))) => conceal_from(to, f, at, Some(from)),
        (to, _) => of_either!(to, to => conceal_from(to, f, at, None)),
    }
    let sbs = |from: usize, to: usize| to.saturating_sub(from).div_ceil(f.sb4) as u64;
    sbs(at.row_start, at.row_end) * sbs(at.col_start, at.col_end)
}

/// [`conceal`], from `last` if it has the shape of `picture`.
fn conceal_from<T: Sample>(
    picture: &mut Picture<T>,
    f: &FrameCtx<'_>,
    at: Bounds,
    last: Option<&Picture<T>>,
) {
    let from = last.filter(|from| {
        let same = |a: &Picture<T>, b: &Picture<T>| {
            a.planes
                .iter()
                .zip(&b.planes)
                .all(|(p, q)| (p.width, p.height) == (q.width, q.height))
        };
        same(from, picture) && from.bit_depth == picture.bit_depth
    });
    let grey = T::new(1 << (picture.bit_depth - 1));
    for (plane, to) in picture.planes.iter_mut().enumerate().take(f.num_planes) {
        let (sx, sy) = f.sub(plane);
        let (x, width) = (
            (at.col_start * 4) >> sx,
            (at.col_end.saturating_sub(at.col_start) * 4) >> sx,
        );
        for y in (at.row_start * 4) >> sy..(at.row_end * 4) >> sy {
            let row = to.row_mut(x, y, width);
            match from.and_then(|from| from.planes.get(plane)) {
                Some(from) => row.copy_from_slice(from.row(x, y, row.len())),
                None => row.fill(grey),
            }
        }
    }
}

/// What the frame of `header` is decoded under.
pub(crate) fn frame_ctx<'a>(
    seq: &'a SequenceHeader,
    header: &'a headers::FrameHeader,
    qmatrix: Option<&'a [u8]>,
) -> FrameCtx<'a> {
    let color = &seq.color_config;
    let big = seq.use_128x128_superblock;
    FrameCtx {
        seq,
        hdr: header,
        bit_depth: u32::from(color.bit_depth()),
        num_planes: usize::from(color.num_planes()),
        sub_x: usize::from(color.subsampling_x),
        sub_y: usize::from(color.subsampling_y),
        mi_rows: header.size.mi_rows as usize,
        mi_cols: header.size.mi_cols as usize,
        sb_size: if big { block::B128X128 } else { block::B64X64 },
        sb4: if big { 32 } else { 16 },
        qmatrix,
        refs: [None; 8],
        motion: None,
        prev_segments: None,
    }
}

impl Decoder {
    /// The CDFs a frame starts from: the defaults, or those its primary reference frame
    /// ended with (`load_cdfs`), their symbol counts cleared.
    fn start_cdfs(&self, header: &headers::FrameHeader, decode: &headers::Decode) -> Cdfs {
        match self.primary(header, decode) {
            Some(stored) => {
                let mut cdfs = stored.cdfs.clone();
                cdfs.clear_counts();
                cdfs
            }
            None => Cdfs::new(header.quantization.base_q_idx),
        }
    }

    /// Decodes the frame `frame` describes, its tiles' symbols coming from `source`.
    pub(super) fn decode_frame<T: TileSource>(
        &mut self,
        source: &mut T,
        frame: &headers::Frame,
        decode: &headers::Decode,
    ) -> Result<Stored, DecodeError> {
        let header = &frame.header;
        let Some(seq) = self.stream.sequence().cloned() else {
            return Err(crate::error::unsupported(
                "an AV1 frame with no sequence header",
            ));
        };
        let color = &seq.color_config;
        check(color.bit_depth() > 10, "AV1 at 12 bits")?;
        check(
            !color.mono_chrome && !(color.subsampling_x && color.subsampling_y),
            "AV1 chroma other than 4:2:0",
        )?;
        if header.quantization.using_qmatrix && self.qmatrix.is_none() {
            self.limits.allocation(30 * 3344, 0)?;
            self.qmatrix = Some(Arc::new(quantizer_matrices()));
        }
        let limits = self.limits;
        let size = &header.size;
        let (cols, rows) = (size.mi_cols as usize, size.mi_rows as usize);
        let (mi, cdef_idx) = grids(cols, rows, &limits)?;
        let mut canvas = Canvas {
            picture: Image::new(
                size.frame_width as usize,
                size.frame_height as usize,
                u32::from(color.bit_depth()),
                color.mono_chrome,
                &limits,
            )?,
            mi,
            cdef_idx,
            lr: LrUnits::default(),
        };
        let cdfs = self.start_cdfs(header, decode);
        self.tools.hit_if(color.bit_depth() == 10, Tool::TenBit);
        self.tools.hit_if(color.mono_chrome, Tool::Monochrome);
        self.tools.hit_if(frame.tiles.len() > 1, Tool::Tiles);
        let qmatrix = self.qmatrix.clone();
        let held = self.references(header, decode, canvas.picture.format());
        let primary = self.primary(header, decode);
        let mut f = frame_ctx(&seq, header, qmatrix.as_deref().map(|m| &m[..]));
        for (slot, stored) in f.refs.iter_mut().skip(1).zip(&held) {
            *slot = stored.as_deref();
        }
        let segmentation = &header.segmentation;
        f.prev_segments = primary
            .as_deref()
            .filter(|p| segmentation.segmentation_enabled && (p.mi_rows, p.mi_cols) == (rows, cols))
            .map(|p| &p.segment_ids[..]);
        let field = if header.use_ref_frame_mvs {
            Some(f.estimate_motion_field(&limits)?)
        } else {
            None
        };
        f.motion = field.as_ref();
        canvas.lr = LrUnits::new(&f, &limits)?;
        let cdfs = self.decode_tiles(source, frame, f, &mut canvas, cdfs)?;
        let mut tools = std::mem::take(&mut self.tools);
        let filtered = post_filter(&f, &mut canvas, &limits, &mut tools);
        self.tools = tools;
        filtered?;
        Ok(store(&f, canvas, cdfs))
    }

    /// Decodes a frame's tiles into `canvas`, each starting from `cdfs`. Gives the CDFs the
    /// frame ends with.
    fn decode_tiles<T: TileSource>(
        &mut self,
        source: &mut T,
        frame: &headers::Frame,
        f: FrameCtx<'_>,
        canvas: &mut Canvas,
        cdfs: Cdfs,
    ) -> Result<Cdfs, DecodeError> {
        let header = f.hdr;
        let info = &header.tile_info;
        let tile_cols = usize::from(info.tile_cols).max(1);
        let last = self.last.clone();
        let mut tools = std::mem::take(&mut self.tools);
        let mut saved = None;
        let mut scratch = Some(Scratch::new(f.mi_cols, f.mi_rows, &self.limits)?);
        let mut workspace = Workspace::new();
        for (number, tile) in frame.tiles.iter().enumerate() {
            let (row, col) = (number / tile_cols, number % tile_cols);
            let bounds = Bounds {
                row_start: at(&info.mi_row_starts, row) as usize,
                row_end: at(&info.mi_row_starts, row + 1) as usize,
                col_start: at(&info.mi_col_starts, col) as usize,
                col_end: at(&info.mi_col_starts, col + 1) as usize,
            };
            let reader = source.open(number, tile, !header.disable_cdf_update);
            let to = Target {
                mi: &mut canvas.mi,
                cdef_idx: &mut canvas.cdef_idx,
                lr: &mut canvas.lr,
                tools: &mut tools,
            };
            let Some(space) = scratch.take() else {
                break;
            };
            let mut tile = Tile::new(f, reader, cdfs.clone(), to, bounds, space);
            let whole = tile.decode(|tile, row, col| {
                let mut painter = Painter {
                    f,
                    picture: &mut canvas.picture,
                    mi: tile.to.mi,
                    tools: tile.to.tools,
                    at: bounds,
                    with: &mut workspace,
                };
                painter.superblock(&mut tile.tape.reel(), row, col);
                tile.tape.clear();
            });
            let (sym, cdf, space) = tile.finish();
            scratch = Some(space);
            let end = source.close(number, sym);
            if !whole || end == End::Past {
                self.stats.damaged_tiles += 1;
                self.stats.concealed_blocks +=
                    conceal(&mut canvas.picture, &f, bounds, last.as_deref());
            } else if end == End::Untidy {
                self.stats.untidy_tiles += 1;
            }
            if number == usize::from(info.context_update_tile_id) {
                saved = Some(cdf);
            }
        }
        self.tools = tools;
        Ok(saved
            .filter(|_| !header.disable_frame_end_update_cdf)
            .unwrap_or(cdfs))
    }

    /// The frames `LAST_FRAME` to `ALTREF_FRAME` name, for an inter frame: none where the
    /// stream never held one, or holds one a conformant stream couldn't predict from (of
    /// another bit depth or chroma format, or more than twice or less than a sixteenth of
    /// the frame's size, 7.11.3.3), which is counted and predicts mid-grey.
    fn references(
        &mut self,
        header: &headers::FrameHeader,
        decode: &headers::Decode,
        format: (u32, bool),
    ) -> [Option<Arc<Stored>>; 7] {
        let Some(slots) = decode.references else {
            return Default::default();
        };
        let frame = [
            header.size.frame_width as usize,
            header.size.frame_height as usize,
        ];
        slots.map(|slot| {
            let stored = self
                .slots
                .get(usize::from(slot))
                .cloned()
                .flatten()
                .filter(|s| {
                    let fits = |i: usize| {
                        let (reference, own) = (at(&s.size, i), at(&frame, i));
                        2 * own >= reference && own <= 16 * reference
                    };
                    s.picture.format() == format && fits(0) && fits(1)
                });
            if stored.is_none() {
                self.stats.missing_references += 1;
            }
            stored
        })
    }

    /// The frame named as primary reference frame, if there is one and the stream holds it.
    fn primary(
        &self,
        header: &headers::FrameHeader,
        decode: &headers::Decode,
    ) -> Option<Arc<Stored>> {
        if header.primary_ref_frame == PRIMARY_REF_NONE {
            return None;
        }
        let ref_slot = at(&header.ref_frame_idx, usize::from(header.primary_ref_frame));
        let picture = at(&decode.pictures, usize::from(ref_slot))?;
        self.slots.get(usize::from(picture))?.clone()
    }
}

/// The grids of a frame of `cols` by `rows` 4x4 blocks: what each block leaves, and
/// `cdef_idx` of each 64x64 block.
pub(super) fn grids(
    cols: usize,
    rows: usize,
    limits: &pieria_core::Limits,
) -> Result<(Grid<Mi>, Grid<i8>), pieria_core::Error> {
    // Blocks reach up to a superblock past the frame's last 4x4 block.
    let mi = Grid::new(cols + 32, rows + 32, limits)?;
    let cdef_idx = Grid::new(cols.div_ceil(16) + 2, rows.div_ceil(16) + 2, limits)?;
    Ok((mi, cdef_idx))
}

#[cfg(test)]
mod tests {
    use pieria_core::Limits;

    use super::grids;
    use crate::picture::Picture;
    use crate::tile::Scratch;

    #[test]
    fn what_an_8k_frame_needs_fits_the_default_limits() {
        let limits = Limits::default();
        let (width, height) = (7680usize, 4320usize);
        let (cols, rows) = (2 * ((width + 7) >> 3), 2 * ((height + 7) >> 3));
        Picture::new(width, height, 10, false, &limits).unwrap();
        let (mi, _) = grids(cols, rows, &limits).unwrap();
        // Every block is there, to the last past the frame's corner.
        assert_eq!((mi.width, mi.height), (cols + 32, rows + 32));
        assert!(!mi.get(cols + 31, rows + 31).skip);
        Scratch::new(cols, rows, &limits).unwrap();
        // An inter frame's motion field too.
        crate::craft::test_frame(|plain| {
            let mut hdr = plain.hdr.clone();
            (hdr.size.frame_width, hdr.size.frame_height) = (width as u32, height as u32);
            (hdr.size.mi_cols, hdr.size.mi_rows) = (cols as u32, rows as u32);
            let f = super::frame_ctx(plain.seq, &hdr, None);
            f.estimate_motion_field(&limits).unwrap();
        });
        // The filters after the tiles: a copy of the frame, its restoration units at their
        // smallest, and film grain's noise.
        let picture = Picture::new(width, height, 10, false, &limits).unwrap();
        picture.clone_within(&limits).unwrap();
        crate::craft::test_frame(|plain| {
            let mut hdr = plain.hdr.clone();
            (hdr.size.frame_width, hdr.size.frame_height) = (width as u32, height as u32);
            hdr.size.upscaled_width = width as u32;
            hdr.loop_restoration.frame_restoration_type = [1; 3];
            hdr.loop_restoration.loop_restoration_size = [64, 32, 32];
            let f = super::frame_ctx(plain.seq, &hdr, None);
            crate::restore::LrUnits::new(&f, &limits).unwrap();
        });
        crate::grain::noise_fits(&picture, &limits).unwrap();
        // And a frame past what the limits allow is still refused.
        assert!(grids(1 << 20, 1 << 20, &limits).is_err());
    }
}
