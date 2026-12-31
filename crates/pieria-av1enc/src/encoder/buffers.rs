//! A frame's buffers: its planes and grid, kept from one frame to the next rather than
//! allocated for each, and the copies of the picture into them and of the reconstruction out.

use std::sync::Mutex;

use pieria_core::Error;

use super::flow::{INVALID, Source};
use super::{Encoder, Picture};
use crate::frame::{FrameState, Grid};
use crate::lean::Rows;
use crate::parallel;
use crate::plane::{Band, Plane, Samples};
use crate::planes_in::Planes;

/// The most sets of planes kept: a frame's source, the room its CDEF is made in, and the
/// reconstruction of the frame before the one a sequence predicts from.
const KEPT: usize = 3;

/// Planes and a grid no frame is using, for the next frame to take: each of a size the
/// encoder already allocates for a frame, so keeping them adds nothing to the largest
/// allocation. A copy of an encoder starts with none.
#[derive(Debug, Default)]
pub(super) struct Spare(Mutex<Kept>);

#[derive(Debug, Default)]
struct Kept {
    planes: Vec<[Plane; 3]>,
    grid: Option<Grid>,
}

impl Clone for Spare {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Spare {
    /// Three planes, luma of `width` × `rows` samples and chroma of half each: kept ones,
    /// whose samples are whatever they were, or new ones.
    pub(super) fn planes(&self, width: usize, rows: usize) -> [Plane; 3] {
        let size = |plane: usize| (width >> plane.min(1), rows >> plane.min(1));
        let fits = |set: &[Plane; 3]| {
            let mut planes = set.iter().enumerate();
            planes.all(|(plane, p)| p.is(size(plane).0, size(plane).1))
        };
        let kept = self.0.lock().ok().and_then(|mut kept| {
            let at = kept.planes.iter().rposition(fits)?;
            Some(kept.planes.swap_remove(at))
        });
        kept.unwrap_or_else(|| {
            std::array::from_fn(|plane| Plane::new(size(plane).0, size(plane).1, 0))
        })
    }

    /// Keeps `planes` for a later frame, unless enough are kept already.
    pub(super) fn keep(&self, planes: [Plane; 3]) {
        if let Ok(mut kept) = self.0.lock()
            && kept.planes.len() < KEPT
        {
            kept.planes.push(planes);
        }
    }

    /// Lets go of everything kept.
    pub(super) fn clear(&self) {
        if let Ok(mut kept) = self.0.lock() {
            *kept = Kept::default();
        }
    }

    /// An empty grid of `cols` × `rows` 4 × 4 blocks: the kept one, or a new one.
    pub(super) fn grid(&self, cols: usize, rows: usize) -> Grid {
        let kept = self.0.lock().ok().and_then(|mut kept| kept.grid.take());
        kept.and_then(|grid| grid.emptied(cols, rows))
            .unwrap_or_else(|| Grid::new(cols, rows))
    }

    /// Keeps `grid` for a later frame.
    pub(super) fn keep_grid(&self, grid: Grid) {
        if let Ok(mut kept) = self.0.lock() {
            kept.grid = Some(grid);
        }
    }
}

impl Encoder {
    /// `picture`, its planes checked to be of the settings' sizes.
    pub(super) fn source<'a>(&self, picture: &Picture<'a>) -> Result<Source<'a>, Error> {
        let planes = [picture.y, picture.u, picture.v];
        let mut both = planes.iter().zip(self.sizes());
        match both.all(|(p, (w, h))| p.len() == w * h) {
            true => self.source_of(crate::planes_in::rows(planes, self.sizes())),
            false => Err(INVALID),
        }
    }

    /// Refuses `planes` that aren't of the settings' sizes and depth.
    pub(crate) fn takes(&self, planes: &Planes) -> Result<(), Error> {
        let deep = matches!(planes, Planes::Ten(_));
        match planes.sizes() == self.sizes().map(|(w, h)| w * h)
            && deep == (self.settings.bit_depth > 8)
        {
            true => Ok(()),
            false => Err(INVALID),
        }
    }

    /// The width and height of a picture's planes.
    pub(crate) fn sizes(&self) -> [(usize, usize); 3] {
        let (width, height) = (self.settings.width as usize, self.settings.height as usize);
        std::array::from_fn(|plane| {
            let sub = usize::from(plane > 0);
            (width.div_ceil(1 << sub), height.div_ceil(1 << sub))
        })
    }

    /// [`Encoder::source`] for `planes` in samples of any size, which may hold more than the
    /// picture past each row's end and past the last row.
    pub(super) fn source_of<'a, S>(
        &self,
        planes: [Rows<'a, S>; 3],
    ) -> Result<Source<'a, S>, Error> {
        let sizes = self.sizes();
        let mut both = planes.iter().zip(&sizes);
        let short = |(samples, stride): &Rows<'_, S>, &(w, h): &(usize, usize)| {
            *stride < w || samples.len() < stride * (h - 1) + w
        };
        if both.any(|(rows, size)| short(rows, size)) {
            return Err(INVALID);
        }
        let max = (1u16 << self.settings.bit_depth) - 1;
        Ok(Source { planes, sizes, max })
    }

    /// Refuses a `picture` whose planes aren't of the settings' sizes or hold a sample past
    /// their depth.
    pub(crate) fn check(&self, picture: &Picture<'_>) -> Result<(), Error> {
        let Source { planes, max, .. } = self.source(picture)?;
        // A sample past the depth sets a bit that none within it has.
        let all = |plane: &[u16]| plane.iter().fold(0, |all, &s| all | s);
        match planes.iter().all(|(plane, _)| all(plane) <= max) {
            true => Ok(()),
            false => Err(INVALID),
        }
    }

    /// Keeps the buffers of `frame`, which is coded or given up, for a later frame.
    pub(super) fn keep_frame(&self, frame: FrameState) {
        let FrameState {
            source,
            recon,
            grid,
            ..
        } = frame;
        for planes in [source, recon] {
            if planes.iter().any(|p| p.width() > 0) {
                self.spare.keep(planes);
            }
        }
        if grid.dims() != (0, 0) {
            self.spare.keep_grid(grid);
        }
    }

    /// The state of a frame at `qindex` with no planes and no grid.
    pub(super) fn bare_frame(&self, qindex: u8) -> FrameState {
        let (width, height) = (self.settings.width as usize, self.settings.height as usize);
        FrameState {
            bit_depth: self.settings.bit_depth,
            qindex,
            width,
            height,
            mi_cols: 2 * width.div_ceil(8),
            mi_rows: 2 * height.div_ceil(8),
            source: Default::default(),
            recon: Default::default(),
            grid: Grid::default(),
        }
    }

    /// The frame state for `picture`: its planes extended to whole superblocks.
    pub(super) fn frame(&self, picture: &Picture<'_>, qindex: u8) -> Result<FrameState, Error> {
        let Source { planes, sizes, max } = self.source(picture)?;
        let bare = self.bare_frame(qindex);
        let (mi_cols, mi_rows) = (bare.mi_cols, bare.mi_rows);
        let (padded_w, padded_h) = bare.padded();
        // Every sample of both is written before it is read: the source's just below, the
        // reconstruction's as its superblocks are searched.
        let mut source = self.spare.planes(padded_w, padded_h);
        let recon = self.spare.planes(padded_w, padded_h);
        // Each plane is copied in by bands of rows, a superblock tall, on every thread.
        let mut jobs = Vec::new();
        for (plane, p) in source.iter_mut().enumerate() {
            let tall = 64 >> plane.min(1);
            for (n, band) in p.bands_mut(tall, tall).into_iter().enumerate() {
                jobs.push(Mutex::new(Some((plane, n * tall, band))));
            }
        }
        let copied = parallel::map(jobs.len(), self.threads.get(), |i| {
            let (plane, top, mut band) = jobs.get(i).and_then(|job| job.lock().ok()?.take())?;
            let (samples, &size) = (planes.get(plane)?, sizes.get(plane)?);
            Some(copy_in(
                &mut band,
                samples.0,
                size,
                (top, 64 >> plane.min(1)),
                max,
            ))
        });
        drop(jobs);
        if copied.contains(&None) {
            return Err(Error::Thread);
        }
        if copied.contains(&Some(false)) {
            return Err(INVALID);
        }
        Ok(FrameState {
            source,
            recon,
            grid: self.spare.grid(mi_cols, mi_rows),
            ..bare
        })
    }
}

/// Copies rows `top` to `top + tall` of a plane of `w` × `h` `samples` into `band`, which
/// holds them: past the plane's right and bottom edges, its last column and row again.
/// Gives whether every sample is at most `max`.
fn copy_in(
    band: &mut Band<'_>,
    samples: &[u16],
    (w, h): (usize, usize),
    (top, tall): (usize, usize),
    max: u16,
) -> bool {
    let mut fine = true;
    for y in top..top + tall {
        let from = y.min(h - 1) * w;
        let line = samples.get(from..from + w).unwrap_or(&[]);
        fine &= line.iter().all(|&s| s <= max);
        let last = line.last().copied().unwrap_or(0);
        let dst = band.row_mut(0, y, usize::MAX);
        let n = line.len().min(dst.len());
        let (inside, past) = dst.split_at_mut(n);
        inside.copy_from_slice(line.get(..n).unwrap_or(&[]));
        past.fill(last);
    }
    fine
}

/// The visible part of `plane` of the reconstruction, by rows.
pub(super) fn crop(frame: &FrameState, plane: usize) -> Vec<u16> {
    let (w, h) = frame.visible(plane);
    let mut out = Vec::with_capacity(w * h);
    if let Some(p) = frame.recon.get(plane) {
        for y in 0..h {
            out.extend_from_slice(p.row(0, y, w));
        }
    }
    out
}

#[cfg(test)]
mod tests;
