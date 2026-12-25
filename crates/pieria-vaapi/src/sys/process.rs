//! Video processing on one display: a session that scales a picture in one surface into another,
//! or changes its bit depth, without it leaving the GPU. A picture made less than half as large is
//! halved first, as a driver's scaling was seen to alias past that.

use std::sync::Arc;

use super::context::{Buffers, Config, Context, Plain, Uses};
use super::decode::failed;
use super::surface::finish;
use super::{Display, Surface};
use crate::error::DecodeError;
use crate::ffi::vpp::{self, ColorProperties, PipelineParameter, Rectangle};
use crate::ffi::{self, ConfigAttrib, attrib, entrypoint};
use crate::readback::Crop;

/// What a session is opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcessSetup {
    /// The size pictures are put out at.
    pub(crate) size: [u32; 2],
    /// The sizes they are made at on the way ([`halves`]).
    pub(crate) halves: Vec<[u32; 2]>,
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
/// its context and its surfaces, in that order; each is destroyed by its last holder.
pub(crate) struct ProcessSession {
    setup: ProcessSetup,
    context: Arc<Context>,
    targets: Vec<Target>,
}

/// Where a picture goes.
struct Target {
    surface: Arc<Surface>,
    /// One for each of the setup's `halves`, used only by jobs on the way to `surface`.
    halves: Vec<Arc<Surface>>,
}

impl ProcessSession {
    /// Opens a session for `setup` on `display`.
    pub(crate) fn open(display: &Arc<Display>, setup: ProcessSetup) -> Result<Self, DecodeError> {
        let offered = display.entrypoints(vpp::PROFILE_NONE);
        if !offered.is_ok_and(|e| e.contains(&entrypoint::VIDEO_PROC)) {
            return Err(crate::error::unsupported("the driver processes no video"));
        }
        let mut attribs = [ConfigAttrib {
            type_: attrib::RT_FORMAT,
            value: setup.rt_format,
        }];
        let does = (vpp::PROFILE_NONE, entrypoint::VIDEO_PROC);
        let config = Config::new(display, does, &mut attribs).map_err(failed)?;
        let formats = (setup.rt_format, setup.fourcc);
        let make = |size, count| {
            // Whole macroblocks, as an encoder reads them.
            let made = Surface::make(display, formats, whole(size), count)
                .map_err(|status| DecodeError::Va("vaCreateSurfaces", status))?;
            if made.len() == count {
                Ok(made)
            } else {
                Err(DecodeError::Driver("fewer surfaces than asked for"))
            }
        };
        let count = setup.held + 1;
        let surfaces = make(setup.size, count)?;
        let extent = whole(setup.size);
        let context = Context::new(config, extent, ffi::PROGRESSIVE, &surfaces).map_err(failed)?;
        let mut targets: Vec<Target> = (surfaces.into_iter())
            .map(|surface| Target {
                surface,
                halves: Vec::new(),
            })
            .collect();
        for &size in &setup.halves {
            for (target, half) in targets.iter_mut().zip(make(size, count)?) {
                target.halves.push(half);
            }
        }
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

    /// Whether a picture put out may be held as well as those that are: there is then a surface
    /// left for the next.
    pub(crate) fn spares(&mut self) -> bool {
        let mut targets = self.targets.iter_mut();
        targets.any(|t| Arc::get_mut(&mut t.surface).is_some())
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
        let free = (self.targets.iter_mut()).position(|t| Arc::get_mut(&mut t.surface).is_some());
        let target = free
            .and_then(|i| self.targets.get(i))
            .ok_or(DecodeError::Internal("no surface free to process into"))?;
        for surface in target.halves.iter().chain([&target.surface]) {
            let settled = surface.wait();
            settled.map_err(|status| DecodeError::Va("vaSyncSurface", status))?;
        }
        let written = self.submit_all(source, crop, target, colour)?;
        Ok((Arc::clone(&target.surface), written))
    }

    /// Submits the jobs that make the picture `crop` names of `source` in `target`. How much of its
    /// surface is written.
    fn submit_all(
        &self,
        source: &Arc<Surface>,
        crop: &Crop,
        target: &Target,
        colour: Colour,
    ) -> Result<[u32; 2], DecodeError> {
        let (mut from, mut area) = (source, [crop.origin, crop.size]);
        for (half, &size) in target.halves.iter().zip(&self.setup.halves) {
            let to = [[0, 0], size];
            self.put(from, [area, to], half, (vpp::FILTER_SCALING_HQ, colour))?;
            (from, area) = (half, to);
        }
        let size = self.setup.size;
        // A picture kept at its size comes out the same either way, sooner by default.
        let flags = if area[1] == size {
            vpp::FILTER_SCALING_DEFAULT
        } else {
            vpp::FILTER_SCALING_HQ
        };
        let target = &target.surface;
        self.put(from, [area, [[0, 0], size]], target, (flags, colour))?;
        // Each in a job of its own: in the picture's, a driver scales the picture differently.
        let filled = edges(area, size)
            .into_iter()
            .try_for_each(|edge| self.put(from, edge, target, (flags, colour)));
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

/// The sizes a picture of `from` is made at on its way to `to`: half as large each time, for as long
/// as more than half of either side has to go. Sides that miss 2:1 only by rounding to even
/// numbers don't count.
pub(crate) fn halves(mut from: [u32; 2], to: [u32; 2]) -> Vec<[u32; 2]> {
    let mut sizes = Vec::new();
    let more = |[from, to]: [u32; 2]| from > to.saturating_mul(2).saturating_add(4);
    while to.iter().all(|&v| v > 0) && (more([from[0], to[0]]) || more([from[1], to[1]])) {
        let half = |[from, to]: [u32; 2]| from.div_ceil(2).next_multiple_of(2).max(to);
        from = [half([from[0], to[0]]), half([from[1], to[1]])];
        sizes.push(from);
    }
    sizes
}

/// `size` up to whole macroblocks of 16, as the surfaces are made.
fn whole(size: [u32; 2]) -> [u32; 2] {
    size.map(|v| v.next_multiple_of(16))
}

/// What fills the surface between a picture put out at `size` and whole macroblocks, as an encoder
/// reads that too: the last two columns of the source's `area` go on to the right, and its
/// last two rows below. Each is an area of the source, then one of the surface.
fn edges(area: Area, size: [u32; 2]) -> Vec<[Area; 2]> {
    let [[x, y], [width, height]] = area;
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
        let targets = self.targets.iter();
        let _ = finish(targets.flat_map(|t| t.halves.iter().chain([&t.surface])));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_the_edges_up_to_whole_macroblocks() {
        let area = [[8, 4], [1916, 804]];
        assert!(edges(area, [1280, 720]).is_empty());
        // From the last two rows, and the last two columns.
        assert_eq!(
            edges(area, [1280, 540]),
            [[[[8, 806], [1916, 2]], [[0, 540], [1280, 4]]]]
        );
        assert_eq!(
            edges(area, [854, 358]),
            [
                [[[1922, 4], [2, 804]], [[854, 0], [10, 358]]],
                [[[8, 806], [1916, 2]], [[0, 358], [864, 10]]],
            ]
        );
    }

    #[test]
    fn halves_until_no_more_than_half_has_to_go() {
        let none: [[u32; 2]; 0] = [];
        assert_eq!(halves([1920, 1080], [1280, 720]), none);
        assert_eq!(halves([1920, 1080], [960, 540]), none);
        // 2.004 to 1, as the width was rounded to an even number.
        assert_eq!(halves([1916, 1080], [956, 540]), none);
        assert_eq!(halves([1920, 1080], [640, 360]), [[960, 540]]);
        assert_eq!(halves([3840, 2160], [640, 360]), [[1920, 1080], [960, 540]]);
        assert_eq!(halves([1918, 802], [858, 358]), [[960, 402]]);
        // Neither side goes below what it has to be.
        assert_eq!(halves([1920, 400], [640, 360]), [[960, 360]]);
        assert_eq!(halves([1920, 1080], [0, 0]), none);
    }
}
