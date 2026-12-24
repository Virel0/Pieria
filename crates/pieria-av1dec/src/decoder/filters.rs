//! What a frame goes through once its tiles are decoded (7.4): the loop filter, CDEF,
//! superres and loop restoration, in that order.

use pieria_core::{Error, Limits};

use super::frame::Canvas;
use crate::cdef::cdef;
use crate::deblock::loop_filter;
use crate::frame::FrameCtx;
use crate::restore::{NONE, loop_restoration};
use crate::superres::upscale;
use crate::tools::{Tool, Tools};

/// Whether the frame's CDEF changes any sample: some block read a strength that isn't 0.
fn cdef_runs(f: &FrameCtx<'_>) -> bool {
    let c = &f.hdr.cdef;
    let used = 1usize << c.cdef_bits.min(3);
    let any = |strengths: &[u8; 8]| strengths.iter().take(used).any(|&s| s != 0);
    f.seq.enable_cdef
        && !f.hdr.coded_lossless
        && !f.hdr.allow_intrabc
        && (any(&c.cdef_y_pri_strength)
            || any(&c.cdef_y_sec_strength)
            || any(&c.cdef_uv_pri_strength)
            || any(&c.cdef_uv_sec_strength))
}

/// Runs the frame's filters over `canvas.picture`, leaving the frame as later frames
/// predict from it and as it is shown before film grain.
pub(super) fn post_filter(
    f: &FrameCtx<'_>,
    canvas: &mut Canvas,
    limits: &Limits,
    tools: &mut Tools,
) -> Result<(), Error> {
    let levels = &f.hdr.loop_filter.loop_filter_level;
    if levels[0] != 0 || levels[1] != 0 {
        loop_filter(f, &canvas.mi, &mut canvas.picture, tools);
    }
    let restores = (0..f.num_planes).any(|plane| f.restoration_type(plane) != NONE);
    let superres = f.hdr.size.use_superres;
    // The frame before CDEF is read by CDEF itself and by loop restoration past a stripe's
    // edge; it is kept only where one of them runs.
    let mut deblocked = None;
    if cdef_runs(f) {
        let before = canvas.picture.clone_within(limits)?;
        cdef(
            f,
            &canvas.mi,
            &canvas.cdef_idx,
            &before,
            &mut canvas.picture,
            tools,
        );
        deblocked = Some(before);
    }
    if superres {
        tools.hit(Tool::Superres);
        if restores {
            deblocked = Some(match &deblocked {
                Some(before) => upscale(f, before, limits)?,
                None => upscale(f, &canvas.picture, limits)?,
            });
        }
        canvas.picture = upscale(f, &canvas.picture, limits)?;
    }
    if restores {
        let after_cdef = canvas.picture.clone_within(limits)?;
        let before = deblocked.as_ref().unwrap_or(&after_cdef);
        loop_restoration(
            f,
            &canvas.lr,
            [&after_cdef, before],
            &mut canvas.picture,
            tools,
        );
    }
    Ok(())
}
