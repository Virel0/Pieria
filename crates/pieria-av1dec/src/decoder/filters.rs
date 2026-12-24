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
use crate::frame::{FrameCtx, Mi};
use crate::picture::{Either, Image, Picture, Shared, of_either};
use crate::plane::{Grid, Sample};
use crate::restore::{LrUnits, NONE, Restoration};
use crate::superres::Upscaler;
use crate::tools::{Tool, Tools};

/// The 4x4 blocks of a step's height.
pub(super) const STEP: usize = 16;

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
    let Canvas {
        picture,
        mi,
        cdef_idx,
        lr,
    } = canvas;
    of_either!(picture, p => filter_picture(f, p, (&*mi, &*cdef_idx, &*lr), limits, tools))
}

/// [`post_filter`] over `picture`, by what the frame's blocks left: their grid, `cdef_idx` and
/// the restoration units.
fn filter_picture<T: Sample>(
    f: &FrameCtx<'_>,
    picture: &mut Picture<T>,
    left: Left<'_>,
    limits: &Limits,
    tools: &mut Tools,
) -> Result<(), Error> {
    let mut filters = Filters::new(f, picture, limits, tools)?;
    for step in 0..steps(f) {
        filters.step(f, picture, left, step, tools);
    }
    if let Some((_, to)) = filters.upscaled {
        *picture = to;
    }
    Ok(())
}

/// What a frame's blocks left for its filters: their grid, `cdef_idx` and the restoration
/// units.
pub(super) type Left<'a> = (&'a Grid<Mi>, &'a Grid<i8>, &'a LrUnits);

/// How many steps the filters take over the frame `f` describes.
pub(super) fn steps(f: &FrameCtx<'_>) -> usize {
    f.mi_rows.div_ceil(STEP)
}

/// How many luma lines from the top are final once the filters did `steps` steps of the frame
/// `f` describes: all of them after the last, which goes on to the frame's end.
pub(super) fn done_after(f: &FrameCtx<'_>, steps: usize) -> usize {
    if steps == self::steps(f) {
        usize::MAX
    } else {
        (steps * STEP * 4).saturating_sub(8)
    }
}

/// Whether what the filters of the frame `f` describes take is within `limits`.
pub(super) fn fits(f: &FrameCtx<'_>, limits: &Limits) -> Result<(), Error> {
    Cdef::<u16>::new(f, limits)?;
    Restoration::new(f, limits)?;
    let size = &f.hdr.size;
    let (width, height) = (size.upscaled_width as usize, size.frame_height as usize);
    Image::fits(width, height, f.bit_depth, f.num_planes == 1, limits)
}

/// The filters of a frame of either kind of sample.
#[derive(Debug)]
pub(super) struct AnyFilters(Either<Filters<u8>, Filters<u16>>);

impl AnyFilters {
    /// [`Filters::new`].
    pub(super) fn new(
        f: &FrameCtx<'_>,
        image: &Image,
        limits: &Limits,
        tools: &mut Tools,
    ) -> Result<Self, Error> {
        Ok(Self(match image {
            Either::Bytes(p) => Either::Bytes(Filters::new(f, p, limits, tools)?),
            Either::Words(p) => Either::Words(Filters::new(f, p, limits, tools)?),
        }))
    }

    /// The planes of the frame as the filters leave it, `image` being the one they run over.
    pub(super) fn shared(&self, image: &Image) -> Shared {
        match (&self.0, image) {
            (Either::Bytes(filters), Either::Bytes(p)) => Either::Bytes(filters.made(p).shared()),
            (Either::Words(filters), Either::Words(p)) => Either::Words(filters.made(p).shared()),
            (_, other) => other.shared(),
        }
    }

    /// Makes the first `lines` luma lines of the frame as the filters leave it final, with
    /// chroma's beside them.
    pub(super) fn publish(&mut self, image: &mut Image, lines: usize) {
        match (&mut self.0, image) {
            (Either::Bytes(filters), Either::Bytes(p)) => filters.made_mut(p).publish(lines),
            (Either::Words(filters), Either::Words(p)) => filters.made_mut(p).publish(lines),
            _ => {}
        }
    }

    /// [`Filters::step`].
    pub(super) fn step(
        &mut self,
        f: &FrameCtx<'_>,
        image: &mut Image,
        left: Left<'_>,
        step: usize,
        tools: &mut Tools,
    ) {
        match (&mut self.0, image) {
            (Either::Bytes(filters), Either::Bytes(p)) => filters.step(f, p, left, step, tools),
            (Either::Words(filters), Either::Words(p)) => filters.step(f, p, left, step, tools),
            _ => {}
        }
    }
}

/// A frame's filters, and what they keep from a step to the next.
#[derive(Debug)]
pub(super) struct Filters<T: Copy> {
    deblocks: bool,
    cdef: Option<Cdef<T>>,
    restoration: Option<Restoration>,
    /// For a frame with superres, the picture at its upscaled width.
    upscaled: Option<(Upscaler, Picture<T>)>,
}

impl<T: Sample> Filters<T> {
    /// The filters of the frame `f` describes, whose samples are `picture`'s.
    pub(super) fn new(
        f: &FrameCtx<'_>,
        picture: &Picture<T>,
        limits: &Limits,
        tools: &mut Tools,
    ) -> Result<Self, Error> {
        let levels = &f.hdr.loop_filter.loop_filter_level;
        let restores = (0..f.num_planes).any(|plane| f.restoration_type(plane) != NONE);
        Ok(Self {
            deblocks: levels[0] != 0 || levels[1] != 0,
            cdef: when(cdef_runs(f), || Cdef::new(f, limits))?,
            restoration: when(restores, || Restoration::new(f, limits))?,
            upscaled: when(f.hdr.size.use_superres, || {
                tools.hit(Tool::Superres);
                let width = f.hdr.size.upscaled_width as usize;
                let (height, depth) = (picture.height, picture.bit_depth);
                let to = Picture::<T>::of(width, height, depth, picture.monochrome, limits)?;
                Ok((Upscaler::new(f), to))
            })?,
        })
    }

    /// The frame as the filters leave it, `picture` being the one they run over.
    fn made<'a>(&'a self, picture: &'a Picture<T>) -> &'a Picture<T> {
        self.upscaled.as_ref().map_or(picture, |(_, to)| to)
    }

    /// [`Filters::made`], to write.
    fn made_mut<'a>(&'a mut self, picture: &'a mut Picture<T>) -> &'a mut Picture<T> {
        self.upscaled.as_mut().map_or(picture, |(_, to)| to)
    }

    /// Runs step `step` over `picture`, the steps before it done.
    pub(super) fn step(
        &mut self,
        f: &FrameCtx<'_>,
        picture: &mut Picture<T>,
        (mi, cdef_idx, units): Left<'_>,
        step: usize,
        tools: &mut Tools,
    ) {
        let last = step + 1 == steps(f);
        if self.deblocks {
            let rows = step * STEP..((step + 1) * STEP).min(f.mi_rows);
            loop_filter(f, mi, picture, rows, tools);
        }
        if let Some(restoration) = &mut self.restoration {
            restoration.keep(f, step, |plane, y, to| {
                if let Some(from) = picture.planes.get(plane) {
                    match &self.upscaled {
                        Some((upscaler, _)) => upscaler.row(plane, from.row(0, y, from.width), to),
                        None => {
                            let row = from.row(0, y, to.len()).iter();
                            to.iter_mut().zip(row).for_each(|(to, &s)| *to = s.into());
                        }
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
        if let Some(cdef) = &mut self.cdef {
            for line in first..end {
                cdef.line(f, mi, cdef_idx, picture, line, tools);
            }
        }
        if let Some((upscaler, to)) = &mut self.upscaled {
            upscaler.rows(f, picture, to, first * 8..end * 8);
        }
        if let Some(restoration) = &mut self.restoration {
            let picture = self.upscaled.as_mut().map_or(&mut *picture, |(_, to)| to);
            restoration.stripe(f, units, picture, step, tools);
            if last {
                // The frame's last rows may lie past the end of the step's stripe.
                restoration.keep(f, step + 1, |_, _, _| {});
                restoration.stripe(f, units, picture, step + 1, tools);
            }
        }
    }
}

#[cfg(test)]
mod tests;
