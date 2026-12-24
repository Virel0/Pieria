//! Decoding a frame on one thread: its tiles read and painted a superblock at a time, each from
//! its own bytes, damaged ones concealed, and the filters run over the whole.

use pieria_core::Error;

use super::filters::post_filter;
#[cfg(test)]
use super::setup::frame_ctx;
use super::setup::{Read, Setup, Stored};
use super::tiles::{End, TileSource};
use crate::finished::Finished;
use crate::frame::{FrameCtx, Mi};
use crate::painter::{Painter, Workspace};
use crate::picture::{Either, Image, Picture, View, of_either};
use crate::plane::{Grid, Sample};
use crate::pool::{Pool, Pools};
use crate::restore::LrUnits;
use crate::tile::{Bounds, Scratch, Target, Tile};
use crate::tools::Tools;

/// What a frame's tiles decode into: its picture, and the grids of what its blocks leave.
pub(super) struct Canvas {
    pub(super) picture: Image,
    pub(super) mi: Grid<Mi>,
    /// `cdef_idx` of each 64x64 block.
    pub(super) cdef_idx: Grid<i8>,
    pub(super) lr: LrUnits,
}

/// What decoding a frame's tiles found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Found {
    pub(super) damaged_tiles: u64,
    pub(super) untidy_tiles: u64,
    pub(super) concealed_blocks: u64,
}

impl Found {
    /// Counts a tile at `at` whose data ended as `end` says, and gives whether it is damaged.
    pub(super) fn count(&mut self, f: &FrameCtx<'_>, at: Bounds, end: End) -> bool {
        match end {
            End::Well => {}
            End::Untidy => self.untidy_tiles += 1,
            End::Past => {
                let sbs = |from: usize, to: usize| to.saturating_sub(from).div_ceil(f.sb4) as u64;
                self.damaged_tiles += 1;
                self.concealed_blocks +=
                    sbs(at.row_start, at.row_end) * sbs(at.col_start, at.col_end);
            }
        }
        end == End::Past
    }
}

/// The picture the frame `f` describes is decoded into, before superres.
pub(super) fn picture(
    f: &FrameCtx<'_>,
    limits: &pieria_core::Limits,
    pools: &Pools,
) -> Result<Image, Error> {
    let size = [f.hdr.size.frame_width, f.hdr.size.frame_height].map(|n| n as usize);
    let mut image = Image::pooled(size, f.bit_depth, f.num_planes == 1, limits, pools)?;
    // The frame's blocks make every sample before another reads it, with two exceptions, both
    // in streams that aren't valid: an intra block copy may point at samples not decoded yet,
    // and a larger frame after this one may be concealed from it.
    image.grey_past(if f.hdr.allow_intrabc {
        [0, 0]
    } else {
        [f.mi_cols * 4, f.mi_rows * 4]
    });
    Ok(image)
}

/// Decodes the frame of `setup`, its tiles' symbols coming from `source`. Gives what is kept of
/// it.
pub(super) fn decode_frame<T: TileSource>(
    source: &mut T,
    setup: &Setup,
    found: &mut Found,
    tools: &mut Tools,
) -> Result<Stored, Error> {
    let limits = &setup.limits;
    let field = setup.motion_field()?;
    let mut f = setup.ctx();
    f.motion = field.as_ref();
    let pools = &setup.pools;
    let (mi, cdef_idx) = grids(f.mi_cols, f.mi_rows, limits, &pools.blocks)?;
    let mut canvas = Canvas {
        picture: picture(&f, limits, pools)?,
        mi,
        cdef_idx,
        lr: LrUnits::new(&f, limits)?,
    };
    let start = setup.start_cdfs();
    let mut saved = None;
    let mut scratch = Scratch::new(f.mi_cols, f.mi_rows, limits)?;
    let mut workspace = Workspace::new();
    for (number, tile) in setup.tiles.iter().enumerate() {
        let bounds = setup.bounds(number);
        let to = Target {
            mi: &mut canvas.mi,
            cdef_idx: &mut canvas.cdef_idx,
            lr: &mut canvas.lr,
            tools: &mut *tools,
        };
        let symbols = source.open(number, tile, !f.hdr.disable_cdf_update);
        let mut tile = Tile::new(f, symbols, start.clone(), to, bounds, scratch);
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
        let (symbols, cdfs, space) = tile.finish();
        scratch = space;
        let end = source.close(number, symbols);
        if found.count(&f, bounds, if whole { end } else { End::Past }) {
            conceal(&mut canvas.picture, &f, bounds, setup.last.as_deref());
        }
        if setup.saves_cdfs_of(number) {
            saved = Some(cdfs);
        }
    }
    post_filter(&f, &mut canvas, limits, tools)?;
    let stored = Stored::new(&f, Finished::whole(canvas.picture));
    stored.set_cdfs(saved.unwrap_or(start));
    stored.set_read(Read::of(&f, &canvas.mi));
    canvas.mi.release(usize::MAX, &pools.blocks);
    Ok(stored)
}

/// Conceals a damaged tile: its samples are taken from the same place in `last`, the frame
/// decoded before, if that has the frame's shape, and are mid-grey otherwise.
pub(super) fn conceal(picture: &mut Image, f: &FrameCtx<'_>, at: Bounds, last: Option<&Stored>) {
    let last = last.map(|last| {
        last.picture.wait(at.row_end * 4);
        last.picture.view()
    });
    match (picture, last) {
        (Either::Bytes(to), Some(Either::Bytes(from))) => conceal_from(to, f, at, Some(from)),
        (Either::Words(to), Some(Either::Words(from))) => conceal_from(to, f, at, Some(from)),
        (to, _) => of_either!(to, to => conceal_from(to, f, at, None)),
    }
}

/// [`conceal`], from `last` if it has the shape of `picture`.
fn conceal_from<T: Sample>(
    picture: &mut Picture<T>,
    f: &FrameCtx<'_>,
    at: Bounds,
    last: Option<View<'_, T>>,
) {
    let from = last.filter(|from| {
        let mut planes = from.planes.iter().zip(&picture.planes);
        let same = planes.all(|(p, q)| (p.width, p.height) == (q.width, q.height));
        same && from.bit_depth == picture.bit_depth
    });
    let grey = T::new(1 << (picture.bit_depth - 1));
    for (plane, to) in picture.planes.iter_mut().enumerate().take(f.num_planes) {
        let (sx, sy) = f.sub(plane);
        let place = |mi: usize, sub: usize| (mi * 4) >> sub;
        let (x, width) = (
            place(at.col_start, sx),
            place(at.col_end.saturating_sub(at.col_start), sx),
        );
        let (from_y, to_y) = (place(at.row_start, sy), place(at.row_end, sy));
        // What the tile's blocks left past the frame's edges goes too: worker threads never
        // paint a damaged tile, and a larger frame may be concealed from there.
        let across = if at.col_end < f.mi_cols {
            width
        } else {
            to.width
        };
        let down = if at.row_end < f.mi_rows {
            to_y
        } else {
            to.height
        };
        for y in from_y..down {
            let row = to.row_mut(x, y, across);
            let (tile, past) = row.split_at_mut(if y < to_y { width.min(row.len()) } else { 0 });
            past.fill(grey);
            match from.as_ref().and_then(|from| from.planes.get(plane)) {
                Some(from) => {
                    let from = from.row(x, y, tile.len());
                    tile.iter_mut().zip(from).for_each(|(to, &s)| *to = s);
                }
                None => tile.fill(grey),
            }
        }
    }
}

/// The grids of a frame of `cols` by `rows` 4x4 blocks: what each block leaves, and
/// `cdef_idx` of each 64x64 block.
pub(super) fn grids(
    cols: usize,
    rows: usize,
    limits: &pieria_core::Limits,
    pool: &Pool<Mi>,
) -> Result<(Grid<Mi>, Grid<i8>), pieria_core::Error> {
    let [mi, cdef_idx] = grid_sizes(cols, rows);
    Ok((
        Grid::pooled(mi[0], mi[1], limits, pool)?,
        Grid::new(cdef_idx[0], cdef_idx[1], limits)?,
    ))
}

/// Whether [`grids`] of a frame of `cols` by `rows` 4x4 blocks are within `limits`.
pub(super) fn grids_fit(
    cols: usize,
    rows: usize,
    limits: &pieria_core::Limits,
) -> Result<(), pieria_core::Error> {
    let [mi, cdef_idx] = grid_sizes(cols, rows);
    Grid::<Mi>::fits(mi[0], mi[1], limits)?;
    Grid::<i8>::fits(cdef_idx[0], cdef_idx[1], limits)
}

/// The sizes of [`grids`]: blocks reach up to a superblock past the frame's last 4x4 block.
fn grid_sizes(cols: usize, rows: usize) -> [[usize; 2]; 2] {
    [
        [cols + 32, rows + 32],
        [cols.div_ceil(16) + 2, rows.div_ceil(16) + 2],
    ]
}

#[cfg(test)]
mod tests {
    use pieria_core::Limits;

    use super::{Bounds, conceal, grids};
    use crate::craft::test_frame_with;
    use crate::decoder::Stored;
    use crate::finished::Finished;
    use crate::picture::{Either, Image, Picture, of_either};
    use crate::plane::Sample;
    use crate::pool::{Pool, Pools};
    use crate::tile::Scratch;

    #[test]
    fn what_an_8k_frame_needs_fits_the_default_limits() {
        let limits = Limits::default();
        let (width, height) = (7680usize, 4320usize);
        let (cols, rows) = (2 * ((width + 7) >> 3), 2 * ((height + 7) >> 3));
        Picture::new(width, height, 10, false, &limits).unwrap();
        let (mi, _) = grids(cols, rows, &limits, &Pool::default()).unwrap();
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
        crate::grain::fits(picture.width, false, &limits).unwrap();
        // And a frame past what the limits allow is still refused.
        assert!(grids(1 << 20, 1 << 20, &limits, &Pool::default()).is_err());
    }

    /// A picture of `width` by `height` samples, `value` in each and past its edges too.
    fn plain(width: usize, height: usize, value: u8) -> Image {
        let (limits, pools) = (Limits::default(), Pools::default());
        let mut image = Image::pooled([width, height], 8, false, &limits, &pools).unwrap();
        of_either!(&mut image, p => {
            for plane in &mut p.planes {
                plane.data.fill(Sample::new(value.into()));
            }
        });
        image
    }

    #[test]
    fn a_concealed_tile_leaves_nothing_of_itself_past_the_frames_edges() {
        let size = |hdr: &mut pieria_headers::av1::FrameHeader| {
            (hdr.size.frame_width, hdr.size.frame_height) = (100, 70);
            (hdr.size.mi_cols, hdr.size.mi_rows) = (26, 18);
        };
        test_frame_with(size, |f| {
            // The second of two tiles, the first being the 64 samples before it.
            let at = Bounds {
                row_start: 0,
                row_end: 18,
                col_start: 16,
                col_end: 26,
            };
            for (last, taken) in [(plain(100, 70, 9), 9), (plain(40, 70, 9), 128)] {
                let mut image = plain(100, 70, 5);
                let last = Stored::new(f, Finished::whole(last));
                conceal(&mut image, f, at, Some(&last));
                let Either::Bytes(p) = &image else {
                    panic!("a picture of 8 bits");
                };
                for (plane, sub) in p.planes.iter().zip([0, 1, 1]) {
                    for (y, row) in plane.data.chunks(plane.width).enumerate() {
                        for (x, &s) in row.iter().enumerate() {
                            let want = match (x << sub, y << sub) {
                                (..64, _) => 5,
                                (..104, ..72) => taken,
                                _ => 128,
                            };
                            assert_eq!(s, want, "({x}, {y}), subsampled by {sub}");
                        }
                    }
                }
            }
        });
    }
}
