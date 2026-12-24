//! A tile's samples made from what was read of it (`tape.rs`): each block predicted, and the
//! residuals of its transform blocks added, a superblock at a time.

use crate::consts::{mode, tx_height, tx_height_log2, tx_width, tx_width_log2};
use crate::frame::{FrameCtx, Mi};
use crate::inter::{self, MAX_SIDE, Warp, WedgeMasks};
use crate::intra::Call;
use crate::picture::{Image, of_either};
use crate::plane::Grid;
use crate::tape::{Palettes, Plan, Reel, Transformed};
use crate::tile::Bounds;
use crate::tools::Tools;
use crate::transform::{Coefs, Transform, add_inverse};
use crate::util::{at, put};

/// `BlockDecoded`: which 4x4 blocks of the superblock being decoded, and of the row above and
/// the column left of it, are decoded, for each plane.
#[derive(Debug, Clone)]
pub(crate) struct Decoded {
    flags: Vec<bool>,
}

/// The superblock's 32 blocks each way, and one before and one after.
const DECODED_SIDE: usize = 34;

impl Decoded {
    fn new() -> Self {
        Self {
            flags: vec![false; 3 * DECODED_SIDE * DECODED_SIDE],
        }
    }

    fn place(plane: usize, y: i32, x: i32) -> usize {
        let (y, x) = ((y + 1).max(0) as usize, (x + 1).max(0) as usize);
        (plane * DECODED_SIDE + y.min(DECODED_SIDE - 1)) * DECODED_SIDE + x.min(DECODED_SIDE - 1)
    }

    /// `BlockDecoded[ plane ][ y ][ x ]`.
    pub(crate) fn get(&self, plane: usize, y: i32, x: i32) -> bool {
        self.flags
            .get(Self::place(plane, y, x))
            .copied()
            .unwrap_or(false)
    }

    /// Sets `BlockDecoded[ plane ][ y ][ x ]`.
    pub(crate) fn set(&mut self, plane: usize, y: i32, x: i32, value: bool) {
        put(&mut self.flags, Self::place(plane, y, x), value);
    }
}

/// What a painter works in, made once and handed from tile to tile.
#[derive(Debug)]
pub(crate) struct Workspace {
    pub(crate) decoded: Decoded,
    /// A transform block's coefficients, and the values between the two passes of its
    /// inverse transform.
    coefs: Coefs,
    mids: Vec<i16>,
    /// The luma samples chroma is predicted from, a chroma block's worth.
    pub(crate) luma: Vec<i32>,
    /// A predicted block's samples.
    pub(crate) pred: Vec<u16>,
    /// `preds`: an inter block's prediction from each of its reference frames, less what
    /// [`inter::BIAS`] says for a compound's, and what the predictions are worked out in.
    pub(crate) preds: [Vec<i16>; 2],
    pub(crate) work: inter::Work,
    /// `Mask`, [`MAX_SIDE`] entries a row, and the wedge masks it may be taken from.
    pub(crate) mask: Vec<u8>,
    pub(crate) wedges: WedgeMasks,
}

impl Workspace {
    pub(crate) fn new() -> Self {
        Self {
            decoded: Decoded::new(),
            coefs: Coefs::new(),
            mids: vec![0; 64 * 32],
            luma: vec![0; 32 * 32],
            pred: vec![0; 64 * 64],
            preds: [vec![0; MAX_SIDE * MAX_SIDE], vec![0; MAX_SIDE * MAX_SIDE]],
            work: inter::Work::default(),
            mask: vec![0; MAX_SIDE * MAX_SIDE],
            wedges: WedgeMasks::new(),
        }
    }
}

/// What the block being painted has besides its plan.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Extras<'t> {
    pub(crate) palettes: Palettes,
    /// `ColorMapY` and `ColorMapUV`, each with how many entries a row of it has.
    pub(crate) maps: [(&'t [u8], usize); 2],
    pub(crate) warp: Option<Warp>,
    /// `MaxLumaW` and `MaxLumaH`: how far its luma is decoded, for chroma from luma.
    pub(crate) max_luma: [usize; 2],
}

/// A tile being painted.
pub(crate) struct Painter<'a> {
    pub(crate) f: FrameCtx<'a>,
    pub(crate) picture: &'a mut Image,
    pub(crate) mi: &'a Grid<Mi>,
    pub(crate) tools: &'a mut Tools,
    pub(crate) at: Bounds,
    pub(crate) with: &'a mut Workspace,
}

impl Painter<'_> {
    /// The block at (`row`, `col`) of the frame, in 4x4 blocks.
    #[inline]
    pub(crate) fn mi(&self, row: usize, col: usize) -> Mi {
        self.mi.get(col, row)
    }

    /// Paints the superblock at (`row`, `col`), the next on `reel`.
    pub(crate) fn superblock(&mut self, reel: &mut Reel<'_>, row: usize, col: usize) {
        self.clear_block_decoded(row, col);
        while let Some(b) = reel.block(row, col, self.f.sb4) {
            self.block(b, reel);
        }
    }

    /// `clear_block_decoded_flags( r, c, sbSize4 )`.
    fn clear_block_decoded(&mut self, row: usize, col: usize) {
        let sb4 = self.f.sb4 as i32;
        for plane in 0..self.f.num_planes {
            let (sx, sy) = self.f.sub(plane);
            let width4 = (self.at.col_end.saturating_sub(col) >> sx) as i32;
            let height4 = (self.at.row_end.saturating_sub(row) >> sy) as i32;
            for y in -1..=(sb4 >> sy) {
                for x in -1..=(sb4 >> sx) {
                    let value = (y < 0 && x < width4) || (x < 0 && y < height4);
                    self.with.decoded.set(plane, y, x, value);
                }
            }
            self.with.decoded.set(plane, sb4 >> sy, -1, false);
        }
    }

    /// The part of `decode_block( )` that makes samples.
    fn block(&mut self, b: &Plan, reel: &mut Reel<'_>) {
        let mut extras = Extras::default();
        if b.palettes != [false; 2] {
            extras.palettes = reel.palettes();
            let sizes = b.map_sizes([self.f.sub_x, self.f.sub_y]);
            for ((map, has), size) in extras.maps.iter_mut().zip(b.palettes).zip(sizes) {
                if has {
                    *map = (reel.color_map(size), size[0]);
                }
            }
        }
        if b.warps {
            extras.warp = reel.warp();
        }
        if b.is_inter {
            self.compute_prediction(b, extras.warp);
        }
        for _ in 0..b.transforms {
            if let Some((block, coefs)) = reel.transform() {
                self.transform_block(b, &mut extras, block, coefs);
            }
        }
    }

    /// The part of `transform_block( )` that makes samples: the block predicted if it is
    /// intra, and the residual of `coefs` added.
    fn transform_block(
        &mut self,
        b: &Plan,
        extras: &mut Extras<'_>,
        block: Transformed,
        coefs: &[u32],
    ) {
        let Transformed { plane, at4, tx, .. } = block;
        let (sx, sy) = self.f.sub(plane);
        let start = [
            ((b.col() >> sx) + at4[0]) * 4,
            ((b.row() >> sy) + at4[1]) * 4,
        ];
        let sb_mask = self.f.sb4 - 1;
        let sub_row = (((b.row() & sb_mask) >> sy) + at4[1]) as i32;
        let sub_col = (((b.col() & sb_mask) >> sx) + at4[0]) as i32;
        let (step_x, step_y) = (tx_width(tx) >> 2, tx_height(tx) >> 2);
        if !b.is_inter {
            if at(&b.palettes, plane.min(1)) {
                self.predict_palette(extras, plane, start, at4, tx);
            } else {
                let uv_mode = usize::from(b.uv_mode);
                let is_cfl = plane > 0 && uv_mode == mode::UV_CFL;
                let mode = match (plane, is_cfl) {
                    (0, _) => usize::from(b.y_mode),
                    (_, true) => mode::DC,
                    _ => uv_mode,
                };
                let (avail_l, avail_u) = b.avail(plane);
                let decoded = &self.with.decoded;
                let call = Call {
                    plane,
                    x: start[0],
                    y: start[1],
                    have_left: avail_l || at4[0] > 0,
                    have_above: avail_u || at4[1] > 0,
                    have_above_right: decoded.get(plane, sub_row - 1, sub_col + step_x as i32),
                    have_below_left: decoded.get(plane, sub_row + step_y as i32, sub_col - 1),
                    mode,
                    log2_w: tx_width_log2(tx),
                    log2_h: tx_height_log2(tx),
                };
                self.predict_intra(b, &call);
                if is_cfl {
                    self.predict_chroma_from_luma(b, extras.max_luma, plane, start, tx);
                }
            }
            if plane == 0 {
                extras.max_luma = [start[0] + step_x * 4, start[1] + step_y * 4];
            }
        }
        if !coefs.is_empty() {
            let transform = Transform {
                tx_size: tx,
                tx_type: block.tx_type,
                lossless: b.lossless,
                bit_depth: self.f.bit_depth,
            };
            let with = &mut *self.with;
            with.coefs.load(coefs);
            of_either!(&mut *self.picture, p => {
                if let Some(plane) = p.planes.get_mut(plane) {
                    add_inverse(&transform, &mut with.coefs, plane, start, &mut with.mids);
                }
            });
        }
        for i in 0..step_y as i32 {
            for j in 0..step_x as i32 {
                self.with.decoded.set(plane, sub_row + i, sub_col + j, true);
            }
        }
    }
}
