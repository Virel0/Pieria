//! Inter prediction (7.11.3) as the frames here use it: one reference frame the size of the
//! frame, so no scaling, no compound prediction, no warped or overlapped motion, and the
//! `EIGHTTAP` (regular) filter throughout, as the frame header says. The motion vector scaling
//! process (7.11.3.3) reduces to a start position in 1/1024 sample units and a step of 1024;
//! the block inter prediction process (7.11.3.4) filters rows, then columns, with the rounding
//! of 7.11.3.2, from samples clamped to the reference frame's last row and column.

use crate::frame::Mv;
use crate::plane::Plane;
use crate::simd::{self, taps::Source};
use crate::tables::SUBPEL_FILTERS;

/// `REF_SCALE_SHIFT`.
const REF_SCALE_SHIFT: u32 = 14;
/// `SUBPEL_BITS`.
const SUBPEL_BITS: u32 = 4;
/// `SCALE_SUBPEL_BITS`.
pub(crate) const SCALE_SUBPEL_BITS: u32 = 10;
/// `InterRound0` at 8 and 10 bits.
const ROUND0: u32 = 3;
/// `InterRound1` for single prediction; `InterPostRound` is then 0.
const ROUND1: u32 = 11;

/// A reference frame: the decoded planes of an earlier frame, each by rows, of which the
/// visible part is read (`RefUpscaledWidth` and `RefFrameHeight`, halved and rounded up for
/// chroma), borrowed rather than copied.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reference<'a> {
    planes: [&'a [u16]; 3],
    /// How many samples each plane holds to a row: its visible width or more.
    strides: [usize; 3],
    widths: [usize; 3],
    heights: [usize; 3],
    /// Whether no sample is 256 or more, so that block sums against a picture of 8 bits
    /// may be made from bytes ([`simd::rows::sad_block_narrow`]).
    narrow: bool,
    /// Small copies of the luma plane for the motion search to begin on.
    coarse: Option<&'a crate::coarse::Coarse>,
}

impl<'a> Reference<'a> {
    /// The reference with small copies of its luma plane for the motion search to begin on.
    pub(crate) fn with_coarse(mut self, coarse: &'a crate::coarse::Coarse) -> Self {
        self.coarse = Some(coarse);
        self
    }

    /// The small copies of the luma plane, if the reference comes with them.
    pub(crate) fn coarse(&self) -> Option<&'a crate::coarse::Coarse> {
        self.coarse
    }

    /// The reference made of `planes`, a frame of `width` × `height` luma samples, 4:2:0;
    /// none if the planes have other sizes.
    pub(crate) fn new(planes: &'a [Vec<u16>; 3], width: usize, height: usize) -> Option<Self> {
        let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
        let widths = [width, cw, cw];
        let heights = [height, ch, ch];
        let fits = planes
            .iter()
            .zip(widths.iter().zip(&heights))
            .all(|(p, (w, h))| p.len() == w * h && *w > 0);
        let [y, u, v] = planes;
        fits.then_some(Self {
            planes: [y, u, v],
            strides: widths,
            widths,
            heights,
            narrow: false,
            coarse: None,
        })
    }

    /// The reference made of the reconstruction `planes` of a frame of `width` × `height`
    /// luma samples, 4:2:0, each plane whole and at least that large; none if one is smaller.
    pub(crate) fn of_planes(planes: &'a [Plane; 3], width: usize, height: usize) -> Option<Self> {
        let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
        let widths = [width, cw, cw];
        let heights = [height, ch, ch];
        let [y, u, v] = planes;
        let (y, u, v) = (y.whole()?, u.whole()?, v.whole()?);
        let strides = planes.each_ref().map(Plane::width);
        let fits = [y, u, v]
            .iter()
            .zip(&strides)
            .zip(widths.iter().zip(&heights))
            .all(|((p, stride), (w, h))| *w > 0 && stride >= w && p.len() >= stride * h);
        fits.then_some(Self {
            planes: [y, u, v],
            strides,
            widths,
            heights,
            narrow: false,
            coarse: None,
        })
    }

    /// The reference as one of a frame of `bit_depth` bits that no sample goes past, which
    /// the encoder's own reconstructions are, for a picture held to the same: at 8 bits,
    /// block sums are then made from bytes.
    pub(crate) fn within(mut self, bit_depth: u8) -> Self {
        self.narrow = bit_depth == 8;
        self
    }

    /// The sample of `plane` at column `x`, row `y`, each clamped into the plane
    /// (`Clip3( 0, lastX, … )`).
    fn at(&self, plane: usize, x: i64, y: i64) -> i32 {
        let (Some(&w), Some(&h), Some(p), Some(&stride)) = (
            self.widths.get(plane),
            self.heights.get(plane),
            self.planes.get(plane),
            self.strides.get(plane),
        ) else {
            return 0;
        };
        let x = x.clamp(0, w as i64 - 1) as usize;
        let y = y.clamp(0, h as i64 - 1) as usize;
        i32::from(p.get(y * stride + x).copied().unwrap_or(0))
    }

    /// Copies the `w` × `h` samples of `plane` whose top left is at `x`, `y` (which may lie
    /// outside the plane) into `out`, by rows.
    pub(crate) fn window<S: From<u16>>(
        &self,
        plane: usize,
        x: i64,
        y: i64,
        w: usize,
        h: usize,
        out: &mut [S],
    ) {
        let (Some(&pw), Some(&ph), Some(p), Some(&stride)) = (
            self.widths.get(plane),
            self.heights.get(plane),
            self.planes.get(plane),
            self.strides.get(plane),
        ) else {
            return;
        };
        // A row whose columns all lie in the plane is read whole, from the plane's first or
        // last row where it lies above or below: what the clamp gives sample by sample.
        let across = x >= 0 && x as usize + w <= pw;
        let last = (ph as i64 - 1).max(0);
        for (i, line) in out.chunks_mut(w).take(h).enumerate() {
            if across {
                let row = (y + i as i64).clamp(0, last) as usize;
                let start = row * stride + x as usize;
                if let Some(src) = p.get(start..start + w) {
                    for (d, &s) in line.iter_mut().zip(src) {
                        *d = s.into();
                    }
                }
            } else {
                for (j, d) in line.iter_mut().enumerate() {
                    *d = (self.at(plane, x + j as i64, y + i as i64) as u16).into();
                }
            }
        }
    }

    /// The `w` × `h` samples of `plane` whose top left is at `x`, `y`: where they lie in the
    /// plane if it holds them all, else gathered in `room` as [`Reference::window`] does.
    fn samples<'b>(
        &'b self,
        plane: usize,
        (x, y): (i64, i64),
        (w, h): (usize, usize),
        room: &'b mut Vec<u16>,
    ) -> Source<'b> {
        if let (Some(&pw), Some(&ph), Some(p), Some(&stride)) = (
            self.widths.get(plane),
            self.heights.get(plane),
            self.planes.get(plane),
            self.strides.get(plane),
        ) && let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y))
            && x + w <= pw
            && y + h <= ph
        {
            return (p.get(y * stride + x..).unwrap_or(&[]), stride);
        }
        room.clear();
        room.resize(w * h, 0);
        self.window(plane, x, y, w, h, room);
        (room, w)
    }
}

/// `Round2Signed( x, n )`.
fn round2_signed(x: i64, n: u32) -> i64 {
    let round = |x: i64| (x + (1 << (n - 1))) >> n;
    if x >= 0 { round(x) } else { -round(-x) }
}

/// The motion vector scaling process (7.11.3.3) at equal frame sizes: `startX` (or `startY`)
/// for a block at sample `pos` of a plane subsampled by `sub`, moved by the component `mv`.
pub(crate) fn start(pos: usize, mv: i32, sub: u32) -> i64 {
    let scale: i64 = 1 << REF_SCALE_SHIFT;
    let half: i64 = 1 << (SUBPEL_BITS - 1);
    let orig = ((pos as i64) << SUBPEL_BITS) + (i64::from(2 * mv) >> sub) + half;
    let base = orig * scale - (half << REF_SCALE_SHIFT);
    let off = (1 << (SCALE_SUBPEL_BITS - SUBPEL_BITS)) / 2;
    round2_signed(base, REF_SCALE_SHIFT + SUBPEL_BITS - SCALE_SUBPEL_BITS) + off
}

/// The taps of `Subpel_Filters[ filter ][ phase ]`.
pub(crate) fn taps_16(filter: usize, phase: usize) -> [i16; 8] {
    let from = (filter * 16 + phase) * 8;
    let taps = SUBPEL_FILTERS.get(from..).and_then(|t| t.first_chunk());
    taps.copied().unwrap_or([0; 8])
}

/// [`taps_16`] in 32 bits.
#[cfg(test)]
fn taps(filter: usize, phase: usize) -> [i32; 8] {
    taps_16(filter, phase).map(i32::from)
}

/// Vectors the two passes of a prediction work in, kept from one prediction to the next:
/// each is cleared and sized by the pass that fills it, so what it holds between is never
/// read.
#[derive(Debug, Default)]
pub(crate) struct Room {
    /// The reference samples the first pass filters, where the plane doesn't hold them all.
    window: Vec<u16>,
    /// The first pass's rows, at most 15 bits and a sign (`simd::taps`).
    rows: Vec<i16>,
    /// The rows of the last [`Column`] given back.
    column: Vec<i16>,
    /// Predictions a refinement measures one after another, and the best of them.
    pub(crate) tried: Vec<u16>,
    pub(crate) kept: Vec<u16>,
}

/// [`predict_in`] into samples of 32 bits.
#[cfg(test)]
#[allow(clippy::too_many_arguments, reason = "the process's own inputs")]
pub(crate) fn predict(
    reference: &Reference<'_>,
    plane: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    mv: Mv,
    bit_depth: u8,
    out: &mut [i32],
) {
    let (mut samples, room) = (vec![0; w * h], &mut Room::default());
    let samples = samples.as_mut_slice();
    predict_in(
        reference,
        (plane, x, y),
        (w, h),
        mv,
        bit_depth,
        samples,
        room,
    );
    for (d, &s) in out.iter_mut().zip(&*samples) {
        *d = i32::from(s);
    }
}

/// Predicts the `w` × `h` block of `plane` at `x`, `y` from `reference` moved by `mv`, into
/// `out` by rows, working in `room`: the block inter prediction process (7.11.3.4) and the
/// clip of 7.11.3.1.
pub(crate) fn predict_in(
    reference: &Reference<'_>,
    (plane, x, y): (usize, usize, usize),
    (w, h): (usize, usize),
    mv: Mv,
    bit_depth: u8,
    out: &mut [u16],
    room: &mut Room,
) {
    let sub = u32::from(plane > 0);
    let (sx, sy) = (start(x, mv[1], sub), start(y, mv[0], sub));
    let (fx, fy) = (((sx >> 6) & 15) as usize, ((sy >> 6) & 15) as usize);
    let (ix, iy) = (sx >> SCALE_SUBPEL_BITS, sy >> SCALE_SUBPEL_BITS);
    if fx == 0 && fy == 0 {
        // Both filters are `{ 0, 0, 0, 128, 0, 0, 0, 0 }`: the rounding leaves a copy.
        reference.window(plane, ix, iy, w, h, out);
        return;
    }
    // The rows the first pass makes: all the second filters from, or the block's own.
    let (rows, top) = if fy == 0 { (h, iy) } else { (h + 7, iy - 3) };
    first_pass(reference, plane, (ix, fx), (top, rows), (w, room));
    second_pass(&room.rows, (w, h), fy, bit_depth, out);
}

/// The first pass of 7.11.3.4 for a block `w` wide whose first column is `ix` and whose
/// filter is that of phase `fx`: `rows` rows of the reference from row `top`, filtered along
/// the row, into `room`'s rows.
///
/// With a whole-sample component, a pass's filter is `{ 0, 0, 0, 128, 0, 0, 0, 0 }`: the
/// first pass then gives 16 times the sample (128 over 2^3), and the second its input
/// rounded by 4 bits (128 over 2^11), so neither needs the eight products.
fn first_pass(
    reference: &Reference<'_>,
    plane: usize,
    (ix, fx): (i64, usize),
    (top, rows): (i64, usize),
    (w, room): (usize, &mut Room),
) {
    // Whatever an earlier pass left in the rows is written over.
    room.rows.resize(w * rows, 0);
    if fx == 0 {
        let (samples, stride) = reference.samples(plane, (ix, top), (w, rows), &mut room.window);
        for (line, row) in room.rows.chunks_mut(w).zip(samples.chunks(stride)) {
            for (d, &s) in line.iter_mut().zip(row) {
                *d = (s << (7 - ROUND0)) as i16;
            }
        }
    } else {
        let source = reference.samples(plane, (ix - 3, top), (w + 7, rows), &mut room.window);
        // EIGHTTAP, or its four-tap form (filter 4) for a side of 4 or less.
        let hf = taps_16(if w <= 4 { 4 } else { 0 }, fx);
        let (at, narrow) = (simd::level(), reference.narrow);
        simd::taps::along(at, source, (w, rows), &hf, narrow, &mut room.rows);
    }
}

/// The second pass of 7.11.3.4 and the clip of 7.11.3.1 to `bit_depth` bits, into `out`: the
/// `w` × `h` block filtered down the columns with the filter of phase `fy` from
/// `intermediate`, the first pass's rows from 3 above the block's first, or from its first if
/// `fy` is 0.
fn second_pass(
    intermediate: &[i16],
    (w, h): (usize, usize),
    fy: usize,
    bit_depth: u8,
    out: &mut [u16],
) {
    let max = (1u16 << bit_depth) - 1;
    if fy == 0 {
        let (shift, round) = (ROUND1 - 7, 1 << (ROUND1 - 8));
        for (d, &v) in out.iter_mut().zip(intermediate).take(w * h) {
            // Wrapping only for a caller's reference with samples past the bit depth.
            *d = (v.wrapping_add(round) >> shift).clamp(0, max as i16) as u16;
        }
    } else {
        let vf = taps_16(if h <= 4 { 4 } else { 0 }, fy);
        simd::taps::down(simd::level(), intermediate, (w, h), &vf, max, out);
    }
}

mod column;
mod sums;
pub(crate) use column::Column;

#[cfg(test)]
mod edges;
#[cfg(test)]
mod tests;
