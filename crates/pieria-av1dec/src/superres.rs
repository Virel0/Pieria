//! Superres (7.16): a frame coded narrower than it is shown, widened by an 8-tap filter
//! after CDEF and before loop restoration.

use pieria_av1_tables::UPSCALE_FILTER;
use pieria_core::{Error, Limits};

use crate::frame::FrameCtx;
use crate::picture::Picture;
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

/// The upscaling process: the frame `from` holds at `FrameWidth`, at `UpscaledWidth`.
pub(crate) fn upscale(f: &FrameCtx<'_>, from: &Picture, limits: &Limits) -> Result<Picture, Error> {
    let size = &f.hdr.size;
    let (frame_w, up_w) = (size.frame_width as usize, size.upscaled_width as usize);
    let mut out = Picture::new(up_w, from.height, from.bit_depth, from.monochrome, limits)?;
    for plane in 0..f.num_planes {
        let (sub_x, sub_y) = f.sub(plane);
        let (down_w, up_plane_w) = ((frame_w + sub_x) >> sub_x, (up_w + sub_x) >> sub_x);
        let plane_h = (from.height + sub_y) >> sub_y;
        let (step, initial) = steps(down_w, up_plane_w);
        let max_x = ((f.mi_cols >> sub_x) * 4) as i64 - 1;
        let (Some(src), Some(dst)) = (from.planes.get(plane), out.planes.get_mut(plane)) else {
            continue;
        };
        for y in 0..plane_h {
            let row = src.row(0, y, src.width);
            for (x, slot) in dst.row_mut(0, y, up_plane_w).iter_mut().enumerate() {
                let src_x = -(1 << SCALE_BITS) + initial + x as i64 * step;
                let whole = src_x >> SCALE_BITS;
                let phase = ((src_x & ((1 << SCALE_BITS) - 1)) >> EXTRA_BITS) as usize;
                let mut sum = 0;
                for k in 0..TAPS {
                    let sample_x = (whole + k as i64 - OFFSET).clamp(0, max_x.max(0));
                    sum += i32::from(at(row, sample_x as usize))
                        * i32::from(at(&UPSCALE_FILTER, phase * TAPS + k));
                }
                *slot = clip1(round2(sum, FILTER_BITS), from.bit_depth);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
