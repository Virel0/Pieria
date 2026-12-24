//! Superres (7.16): a frame coded narrower than it is shown, widened by an 8-tap filter
//! after CDEF and before loop restoration.

use std::ops::Range;

use pieria_av1_tables::UPSCALE_FILTER;

use crate::frame::FrameCtx;
use crate::picture::Picture;
use crate::plane::Sample;
use crate::util::{at, clip1, round2};

/// `SUPERRES_SCALE_BITS`, `SUPERRES_EXTRA_BITS`, `SUPERRES_FILTER_TAPS` and
/// `SUPERRES_FILTER_OFFSET`, and `FILTER_BITS`.
const SCALE_BITS: u32 = 14;
const EXTRA_BITS: u32 = 8;
const TAPS: usize = 8;
const OFFSET: i64 = 3;
const FILTER_BITS: u32 = 7;

/// Where the samples of an upscaled row come from: `stepX` and `initialSubpelX` for a plane
/// `down` samples wide widened to `up`.
pub(crate) fn steps(down: usize, up: usize) -> (i64, i64) {
    let (down, up) = (down as i64, (up as i64).max(1));
    let step = ((down << SCALE_BITS) + up / 2) / up;
    let err = up * step - (down << SCALE_BITS);
    let initial =
        (-((up - down) << (SCALE_BITS - 1)) + up / 2) / up + (1 << (EXTRA_BITS - 1)) - err / 2;
    (step, initial & ((1 << SCALE_BITS) - 1))
}

/// The upscaling process of a frame's rows, from `FrameWidth` samples to `UpscaledWidth`.
#[derive(Debug)]
pub(crate) struct Upscaler {
    /// `stepX`, `initialSubpelX` and `lastX` of luma, then of chroma.
    places: [(i64, i64, i64); 2],
    bit_depth: u32,
}

impl Upscaler {
    /// What widens the frame `f` describes.
    pub(crate) fn new(f: &FrameCtx<'_>) -> Self {
        let size = &f.hdr.size;
        let (frame_w, up_w) = (size.frame_width as usize, size.upscaled_width as usize);
        let places = [0, 1].map(|plane| {
            let (sub_x, _) = f.sub(plane);
            let (step, initial) = steps((frame_w + sub_x) >> sub_x, (up_w + sub_x) >> sub_x);
            (
                step,
                initial,
                (((f.mi_cols >> sub_x) * 4) as i64 - 1).max(0),
            )
        });
        Self {
            places,
            bit_depth: f.bit_depth,
        }
    }

    /// Widens `row` of plane `plane` into `to`.
    pub(crate) fn row<T: Sample, U: Sample>(&self, plane: usize, row: &[T], to: &mut [U]) {
        let (step, initial, max_x) = at(&self.places, plane.min(1));
        for (x, slot) in to.iter_mut().enumerate() {
            let src_x = -(1 << SCALE_BITS) + initial + x as i64 * step;
            let whole = src_x >> SCALE_BITS;
            let phase = ((src_x & ((1 << SCALE_BITS) - 1)) >> EXTRA_BITS) as usize;
            let mut sum = 0;
            for k in 0..TAPS {
                let sample_x = (whole + k as i64 - OFFSET).clamp(0, max_x);
                let s: i32 = at(row, sample_x as usize).into();
                sum += s * i32::from(at(&UPSCALE_FILTER, phase * TAPS + k));
            }
            *slot = U::new(clip1(round2(sum, FILTER_BITS), self.bit_depth).into());
        }
    }

    /// Widens the luma rows `rows` of `from`, from an even one to an even one, and the chroma
    /// rows beside them into `to`, as far as the frame reaches.
    pub(crate) fn rows<T: Sample>(
        &self,
        f: &FrameCtx<'_>,
        from: &Picture<T>,
        to: &mut Picture<T>,
        rows: Range<usize>,
    ) {
        let planes = from.planes.iter().zip(&mut to.planes);
        for (plane, (from, to)) in planes.enumerate().take(f.num_planes) {
            let (_, sub_y) = f.sub(plane);
            let [width, height] = f.upscaled_plane_size(plane);
            for y in rows.start >> sub_y..(rows.end >> sub_y).min(height) {
                self.row(plane, from.row(0, y, from.width), to.row_mut(0, y, width));
            }
        }
    }
}

/// The upscaling process: the frame `from` holds at `FrameWidth`, at `UpscaledWidth`.
#[cfg(test)]
pub(crate) fn upscale(
    f: &FrameCtx<'_>,
    from: &Picture,
    limits: &pieria_core::Limits,
) -> Result<Picture, pieria_core::Error> {
    let width = f.hdr.size.upscaled_width as usize;
    let mut out = Picture::new(width, from.height, from.bit_depth, from.monochrome, limits)?;
    Upscaler::new(f).rows(f, from, &mut out, 0..from.height.next_multiple_of(2));
    Ok(out)
}

#[cfg(test)]
mod tests;
