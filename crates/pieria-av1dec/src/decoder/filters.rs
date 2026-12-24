//! What a frame goes through once its tiles are decoded (7.4): the loop filter, CDEF,
//! superres and loop restoration.
//!
//! The specification runs each over the whole frame before the next. Here the frame goes
//! through all of them in steps of 64 luma rows, in place, so that its samples are still in
//! the processor's caches from one to the next and no copy of the frame is made. Each filter
//! ends its step where the rows it reads are final:
//!
//! - the loop filter runs over the step's rows, and changes up to 6 rows of the step above
//!   (2 of chroma), reading one more;
//! - CDEF, which reads 2 rows below a block, stops 8 luma rows before the step's end;
//! - loop restoration's stripes end there as well, by the specification. The rows either side
//!   of a stripe's end that it reads from before CDEF are kept before CDEF reaches them.
//!
//! The last step goes on to the frame's end.

use pieria_core::{Error, Limits};

use super::frame::Canvas;
use crate::cdef::{Cdef, LINES};
use crate::deblock::loop_filter;
use crate::frame::FrameCtx;
use crate::picture::Picture;
use crate::restore::{NONE, Restoration};
use crate::superres::Upscaler;
use crate::tools::{Tool, Tools};

/// The 4x4 blocks of a step's height.
const STEP: usize = 16;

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

/// `made( )` if `runs`.
fn when<T>(runs: bool, made: impl FnOnce() -> Result<T, Error>) -> Result<Option<T>, Error> {
    runs.then(made).transpose()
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
    let deblocks = levels[0] != 0 || levels[1] != 0;
    let restores = (0..f.num_planes).any(|plane| f.restoration_type(plane) != NONE);
    let mut cdef = when(cdef_runs(f), || Cdef::new(f, limits))?;
    let mut restoration = when(restores, || Restoration::new(f, limits))?;
    let mut upscaled = when(f.hdr.size.use_superres, || {
        tools.hit(Tool::Superres);
        let p = &canvas.picture;
        let width = f.hdr.size.upscaled_width as usize;
        let to = Picture::new(width, p.height, p.bit_depth, p.monochrome, limits)?;
        Ok((Upscaler::new(f), to))
    })?;
    let steps = f.mi_rows.div_ceil(STEP);
    for step in 0..steps {
        let picture = &mut canvas.picture;
        let last = step + 1 == steps;
        if deblocks {
            let rows = step * STEP..((step + 1) * STEP).min(f.mi_rows);
            loop_filter(f, &canvas.mi, picture, rows, tools);
        }
        if let Some(restoration) = &mut restoration {
            restoration.keep(f, step, |plane, y, to| {
                if let Some(from) = picture.planes.get(plane) {
                    match &upscaled {
                        Some((upscaler, _)) => upscaler.row(plane, from.row(0, y, from.width), to),
                        None => to.copy_from_slice(from.row(0, y, to.len())),
                    }
                }
            });
        }
        // The lines of 8 luma rows that are done with in this step.
        let first = (step * LINES).saturating_sub(1);
        let end = if last {
            f.mi_rows / 2
        } else {
            (step + 1) * LINES - 1
        };
        if let Some(cdef) = &mut cdef {
            for line in first..end {
                cdef.line(f, &canvas.mi, &canvas.cdef_idx, picture, line, tools);
            }
        }
        if let Some((upscaler, to)) = &mut upscaled {
            upscaler.rows(f, picture, to, first * 8..end * 8);
        }
        if let Some(restoration) = &mut restoration {
            let picture = upscaled.as_mut().map_or(picture, |(_, to)| to);
            restoration.stripe(f, &canvas.lr, picture, step, tools);
            if last {
                // The frame's last rows may lie past the end of the step's stripe.
                restoration.keep(f, step + 1, |_, _, _| {});
                restoration.stripe(f, &canvas.lr, picture, step + 1, tools);
            }
        }
    }
    if let Some((_, to)) = upscaled {
        canvas.picture = to;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
