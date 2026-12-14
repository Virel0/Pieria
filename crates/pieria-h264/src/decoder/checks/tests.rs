use std::mem::size_of_val;

use pieria_core::Limits;

use super::*;
use crate::picture::{Current, Motion, Planes};

/// The bytes the vectors of a set of planes and of a picture's motion hold.
fn picture_bytes(planes: &Planes, motion: &Motion) -> u64 {
    (planes.y.len() + planes.cb.len() + planes.cr.len()) as u64
        + size_of_val(motion.mv.as_slice()) as u64
        + size_of_val(motion.refs.as_slice()) as u64
        + size_of_val(motion.pics.as_slice()) as u64
        + size_of_val(motion.fields.as_slice()) as u64
}

#[test]
fn the_budget_counts_every_picture_and_grid_the_decoder_holds() {
    // A picture of 30 by 17 macroblocks: what the decoder allocates for the picture being
    // decoded (planes, motion, grids), the grey stand-in, each frame of the buffer, and the
    // NV12 frame handed on, against the model.
    let (w, h) = (30, 17);
    let mbs = (w * h) as u64;
    let limits = Limits::default();
    let work = Current::new(w, h, &limits).unwrap();
    let grids = size_of_val(work.mbs.as_slice())
        + work.counts.len()
        + work.chroma_counts.iter().map(Vec::len).sum::<usize>()
        + work.modes.len()
        + size_of_val(work.mvd.as_slice());
    let picture = picture_bytes(&work.planes, &work.motion);
    let output = (w * 16 * h * 16 * 3 / 2) as u64;
    for frames in [0, 1, 16] {
        let held = (frames as u64 + 2) * picture + grids as u64 + output;
        assert!(bytes_needed(mbs, frames) >= held, "{frames} frames");
        // And not far above it: within 5 %.
        assert!(
            bytes_needed(mbs, frames) * 100 <= held * 105,
            "{frames} frames"
        );
    }
}
