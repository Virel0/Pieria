//! Decoding one frame: its picture and grids made, its tiles decoded each from its own
//! bytes, and what it leaves for the frames after it.

use pieria_av1_tables::quantizer_matrices;
use pieria_headers::av1::{self as headers, PRIMARY_REF_NONE, SequenceHeader};
use std::sync::Arc;

use super::{Decoder, Stored, check};
use crate::cdf::Cdfs;
use crate::consts::block;
use crate::ec::{Reader, Symbols};
use crate::error::DecodeError;
use crate::frame::{FrameCtx, Mi};
use crate::picture::Picture;
use crate::plane::Grid;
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

/// Conceals a damaged tile: its samples are taken from the same place in `last`, the frame
/// decoded before, if that has the frame's shape, and are mid-grey otherwise. Gives the
/// superblocks concealed.
fn conceal(picture: &mut Picture, f: &FrameCtx<'_>, at: Bounds, last: Option<&Stored>) -> u64 {
    let from = last.map(|stored| &stored.picture).filter(|from| {
        let same = |a: &Picture, b: &Picture| {
            a.planes
                .iter()
                .zip(&b.planes)
                .all(|(p, q)| (p.width, p.height) == (q.width, q.height))
        };
        same(from, picture) && from.bit_depth == picture.bit_depth
    });
    let grey = 1u16 << (picture.bit_depth - 1);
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
    let sbs = |from: usize, to: usize| to.saturating_sub(from).div_ceil(f.sb4) as u64;
    sbs(at.row_start, at.row_end) * sbs(at.col_start, at.col_end)
}

/// What the frame of `header` is decoded under.
fn frame_ctx<'a>(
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
    }
}

impl Decoder {
    /// The CDFs a frame starts from: the defaults, or those its primary reference frame
    /// ended with (`load_cdfs`), their symbol counts cleared.
    fn start_cdfs(&self, header: &headers::FrameHeader, decode: &headers::Decode) -> Cdfs {
        let base = header.quantization.base_q_idx;
        if header.primary_ref_frame == PRIMARY_REF_NONE {
            return Cdfs::new(base);
        }
        let ref_slot = at(&header.ref_frame_idx, usize::from(header.primary_ref_frame));
        let picture = at(&decode.pictures, usize::from(ref_slot));
        let stored = picture.and_then(|p| self.slots.get(usize::from(p))?.as_ref());
        match stored {
            Some(stored) => {
                let mut cdfs = stored.cdfs.clone();
                cdfs.clear_counts();
                cdfs
            }
            None => Cdfs::new(base),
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
        self.check_stage(header)?;
        if header.quantization.using_qmatrix && self.qmatrix.is_none() {
            self.limits.allocation(30 * 3344, 0)?;
            self.qmatrix = Some(Arc::new(quantizer_matrices()));
        }
        let limits = self.limits;
        let size = &header.size;
        let mut picture = Picture::new(
            size.frame_width as usize,
            size.frame_height as usize,
            u32::from(color.bit_depth()),
            color.mono_chrome,
            &limits,
        )?;
        let (cols, rows) = (size.mi_cols as usize, size.mi_rows as usize);
        let (mut mi, mut cdef_idx) = grids(cols, rows, &limits)?;
        let mut cdfs = self.start_cdfs(header, decode);
        let mut tools = std::mem::take(&mut self.tools);
        tools.hit_if(color.bit_depth() == 10, Tool::TenBit);
        tools.hit_if(color.mono_chrome, Tool::Monochrome);
        tools.hit_if(frame.tiles.len() > 1, Tool::Tiles);
        let (qmatrix, last) = (self.qmatrix.clone(), self.last.clone());
        let f = frame_ctx(&seq, header, qmatrix.as_deref().map(|m| &m[..]));
        let info = &header.tile_info;
        let tile_cols = usize::from(info.tile_cols).max(1);
        let mut saved = None;
        let mut scratch = Some(Scratch::new(cols, rows, &limits)?);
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
                picture: &mut picture,
                mi: &mut mi,
                cdef_idx: &mut cdef_idx,
                tools: &mut tools,
            };
            let Some(space) = scratch.take() else {
                break;
            };
            let mut tile = Tile::new(f, reader, cdfs.clone(), to, bounds, space);
            let whole = tile.decode();
            let (sym, cdf, space) = tile.finish();
            scratch = Some(space);
            let end = source.close(number, sym);
            if !whole || end == End::Past {
                self.stats.damaged_tiles += 1;
                self.stats.concealed_blocks += conceal(&mut picture, &f, bounds, last.as_deref());
            } else if end == End::Untidy {
                self.stats.untidy_tiles += 1;
            }
            if number == usize::from(info.context_update_tile_id) {
                saved = Some(cdf);
            }
        }
        if !header.disable_frame_end_update_cdf
            && let Some(saved) = saved
        {
            cdfs = saved;
        }
        self.tools = tools;
        picture.width = size.upscaled_width as usize;
        Ok(Stored { picture, cdfs })
    }

    /// Refuses the frames this stage of the decoder doesn't decode yet.
    fn check_stage(&self, header: &headers::FrameHeader) -> Result<(), DecodeError> {
        // A frame with film grain is meant to be seen with it: handing it on without would
        // show another picture than the stream describes.
        check(header.film_grain.apply_grain, "AV1 film grain")?;
        check(!header.is_intra(), "AV1 inter frames")?;
        check(header.allow_intrabc, "AV1 intra block copy")?;
        check(header.size.use_superres, "AV1 superres")?;
        let filter = &header.loop_filter;
        let deblock = filter.loop_filter_level[0] != 0 || filter.loop_filter_level[1] != 0;
        check(
            deblock && !header.coded_lossless,
            "the AV1 deblocking filter",
        )?;
        let cdef = &header.cdef;
        let strengths = cdef
            .cdef_y_pri_strength
            .iter()
            .chain(&cdef.cdef_y_sec_strength);
        let chroma = cdef
            .cdef_uv_pri_strength
            .iter()
            .chain(&cdef.cdef_uv_sec_strength);
        let any = strengths.chain(chroma).any(|&s| s != 0);
        check(any && !header.coded_lossless, "AV1 CDEF")?;
        check(header.loop_restoration.uses_lr, "AV1 loop restoration")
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
        // And a frame past what the limits allow is still refused.
        assert!(grids(1 << 20, 1 << 20, &limits).is_err());
    }
}
