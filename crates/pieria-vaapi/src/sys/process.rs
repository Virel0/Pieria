//! Video processing on one display: a session that scales a picture in one surface into another,
//! or changes its bit depth, without it leaving the GPU.

use std::sync::Arc;

use super::context::{Buffers, Config, Context, Plain, Uses};
use super::decode::failed;
use super::surface::finish;
use super::{Display, Surface};
use crate::error::DecodeError;
use crate::ffi::vpp::{self, ColorProperties, PipelineParameter, Rectangle};
use crate::ffi::{self, entrypoint};
use crate::readback::Crop;

/// What a session is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcessSetup {
    /// The size pictures are put out at.
    pub(crate) size: [u32; 2],
    /// The `VA_RT_FORMAT_*` and image format of the pictures put out.
    pub(crate) rt_format: u32,
    pub(crate) fourcc: u32,
    /// How many pictures put out may be held at once.
    pub(crate) held: usize,
}

/// A picture's colour, the same before and after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Colour {
    /// Where chroma samples sit, as `VA_CHROMA_SITING_*`.
    pub(crate) siting: u8,
    /// Whether samples use the full range.
    pub(crate) full_range: bool,
}

/// A session. Dropping it waits for its jobs, those of pictures still held too, then lets go of
/// its context and its surfaces; each is destroyed by its last holder, a surface after its context.
pub(crate) struct ProcessSession {
    setup: ProcessSetup,
    context: Arc<Context>,
    /// Where pictures go, the one made longest ago first.
    targets: Vec<Arc<Surface>>,
}

impl ProcessSession {
    /// Opens a session for `setup` on `display`.
    pub(crate) fn open(display: &Arc<Display>, setup: ProcessSetup) -> Result<Self, DecodeError> {
        let offered = display.entrypoints(vpp::PROFILE_NONE);
        if !offered.is_ok_and(|e| e.contains(&entrypoint::VIDEO_PROC)) {
            return Err(crate::error::unsupported("the driver processes no video"));
        }
        // With no format named: the surfaces say it. A driver was seen to refuse 10 bits named here,
        // and to write them all the same (docs/observations/vaapi-surfaces.md).
        let does = (vpp::PROFILE_NONE, entrypoint::VIDEO_PROC);
        let config = Config::new(display, does, &mut []).map_err(failed)?;
        let formats = (setup.rt_format, setup.fourcc);
        // Whole macroblocks, as an encoder reads them.
        let extent = whole(setup.size);
        let count = setup.held + 1;
        let targets = Surface::make(display, formats, extent, count)
            .map_err(|status| DecodeError::Va("vaCreateSurfaces", status))?;
        if targets.len() != count {
            return Err(DecodeError::Driver("fewer surfaces than asked for"));
        }
        let context = Context::new(config, extent, ffi::PROGRESSIVE, &targets).map_err(failed)?;
        Ok(Self {
            setup,
            context,
            targets,
        })
    }

    /// What it was opened for.
    pub(crate) fn setup(&self) -> &ProcessSetup {
        &self.setup
    }

    /// Whether it was opened on `display`, whose surfaces alone it takes.
    pub(crate) fn is_on(&self, display: &Arc<Display>) -> bool {
        let mut targets = self.targets.iter();
        targets.all(|t| Arc::ptr_eq(t.display(), display))
    }

    /// Whether a picture put out may be held as well as those that are: there is then a surface
    /// left for the next.
    pub(crate) fn spares(&mut self) -> bool {
        let mut targets = self.targets.iter_mut();
        targets.any(|t| Arc::get_mut(t).is_some())
    }

    /// Processes the part `crop` names of the picture in `source`, a surface of the same display:
    /// gives the surface it goes to, not waited for, and how much of that is written, from the top
    /// left. That surface holds `source` until it was waited for: nothing may write it before.
    pub(crate) fn run(
        &mut self,
        source: &Arc<Surface>,
        crop: &Crop,
        colour: Colour,
    ) -> Result<(Arc<Surface>, [u32; 2]), DecodeError> {
        let free = (self.targets.iter_mut()).position(|t| Arc::get_mut(t).is_some());
        let at = free.ok_or(DecodeError::Internal("no surface free to process into"))?;
        let target = self.targets.remove(at);
        self.targets.push(Arc::clone(&target));
        // Whoever had the picture last made there was told how it went: here only its job matters.
        if let Err(status) = target.wait()
            && target.unfinished()
        {
            return Err(DecodeError::Va("vaSyncSurface", status));
        }
        let written = self.submit_all(source, crop, &target, colour)?;
        Ok((target, written))
    }

    /// Waits for every picture made, in the order they were: one thread at a time waits for a
    /// context's jobs, so one that waited for the last first would keep the encoder from those
    /// that are done sooner. An encoder's own jobs on them aren't waited for.
    pub(crate) fn settle(&self) {
        let mine = |t: &&Arc<Surface>| t.unfinished_of(&self.context);
        finish(self.targets.iter().filter(mine));
    }

    /// Submits the jobs that make the picture `crop` names of `source` in `target`. How much of its
    /// surface is written.
    fn submit_all(
        &self,
        source: &Arc<Surface>,
        crop: &Crop,
        target: &Surface,
        colour: Colour,
    ) -> Result<[u32; 2], DecodeError> {
        let area = [crop.origin, crop.size];
        let size = self.setup.size;
        // A picture kept at its size comes out the same either way, sooner by default.
        let flags = if area[1] == size {
            vpp::FILTER_SCALING_DEFAULT
        } else {
            vpp::FILTER_SCALING_HQ
        };
        self.put(source, [area, [[0, 0], size]], target, (flags, colour))?;
        // Each in a job of its own: in the picture's, a driver scales the picture differently.
        let filled = edges(crop, size)
            .into_iter()
            .try_for_each(|edge| self.put(source, edge, target, (flags, colour)));
        Ok(if filled.is_ok() { whole(size) } else { size })
    }

    /// Submits the processing of an area of `source` into one of `target`: `[from, to]`,
    /// scaled as `flags` says, its colour as `colour` does.
    fn put(
        &self,
        source: &Arc<Surface>,
        [from, to]: [Area; 2],
        target: &Surface,
        (filter_flags, colour): (u32, Colour),
    ) -> Result<(), DecodeError> {
        let (from, to) = (rectangle(from)?, rectangle(to)?);
        let colour = ColorProperties {
            chroma_sample_location: colour.siting,
            color_range: if colour.full_range {
                vpp::RANGE_FULL
            } else {
                vpp::RANGE_REDUCED
            },
            ..ColorProperties::default()
        };
        let parameter = PipelineParameter {
            surface: source.id(),
            surface_region: &from,
            output_region: &to,
            // The same on both sides, whatever the stream's are: colours stay as they're coded,
            // where a driver left to guess goes by the size.
            surface_color_standard: vpp::COLOR_STANDARD_BT709,
            output_color_standard: vpp::COLOR_STANDARD_BT709,
            input_color_properties: colour,
            output_color_properties: colour,
            // Transparent, so what lies outside `to` stays as it is.
            output_background_color: 0,
            filter_flags,
            ..PipelineParameter::default()
        };
        let mut made = Buffers::new(&self.context);
        // What the parameter points to, the two regions, is live until after `vaEndPicture`; its
        // other pointers are null.
        made.add(vpp::PIPELINE_PARAMETER, std::slice::from_ref(&parameter))
            .map_err(failed)?;
        let uses = Uses {
            reads: vec![Arc::clone(source)],
            ..Uses::default()
        };
        made.submit(target, uses).map_err(failed)
    }
}

impl Plain for PipelineParameter {}

/// An area of a surface: its top left, then its width and height.
type Area = [[u32; 2]; 2];

/// `size` up to whole macroblocks of 16, as the surfaces are made.
fn whole(size: [u32; 2]) -> [u32; 2] {
    size.map(|v| v.next_multiple_of(16))
}

/// What fills the surface between a picture put out at `size` and whole macroblocks, as an encoder
/// reads that too: the last two columns of the source's part `crop` go on to the right, and its
/// last two rows below. Each is an area of the source, then one of the surface.
fn edges(crop: &Crop, size: [u32; 2]) -> Vec<[Area; 2]> {
    let ([x, y], [width, height]) = (crop.origin, crop.size);
    let past = [width.saturating_sub(2), height.saturating_sub(2)];
    let [coded_width, coded_height] = whole(size);
    let mut edges = Vec::new();
    if coded_width > size[0] {
        let to = [[size[0], 0], [coded_width - size[0], size[1]]];
        edges.push([[[x + past[0], y], [width - past[0], height]], to]);
    }
    if coded_height > size[1] {
        let to = [[0, size[1]], [coded_width, coded_height - size[1]]];
        edges.push([[[x, y + past[1]], [width, height - past[1]]], to]);
    }
    edges
}

/// `area` as libva's 16 bits hold it.
fn rectangle([[x, y], [width, height]]: Area) -> Result<Rectangle, DecodeError> {
    let signed = |v| i16::try_from(v).ok();
    let unsigned = |v| u16::try_from(v).ok();
    let made = || {
        Some(Rectangle {
            x: signed(x)?,
            y: signed(y)?,
            width: unsigned(width)?,
            height: unsigned(height)?,
        })
    };
    made().ok_or_else(|| crate::error::unsupported("a picture larger than VA-API processes"))
}

impl Drop for ProcessSession {
    fn drop(&mut self) {
        // Those of pictures still held too, whoever holds them.
        finish(self.targets.iter());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_the_edges_up_to_whole_macroblocks() {
        let crop = Crop {
            origin: [8, 4],
            size: [1916, 804],
            bytes: 1,
        };
        assert!(edges(&crop, [1280, 720]).is_empty());
        // From the last two rows, and the last two columns.
        assert_eq!(
            edges(&crop, [1280, 540]),
            [[[[8, 806], [1916, 2]], [[0, 540], [1280, 4]]]]
        );
        assert_eq!(
            edges(&crop, [854, 358]),
            [
                [[[1922, 4], [2, 804]], [[854, 0], [10, 358]]],
                [[[8, 806], [1916, 2]], [[0, 358], [864, 10]]],
            ]
        );
    }
}
