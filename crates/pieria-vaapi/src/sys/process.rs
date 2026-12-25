//! Video processing on one display: a session that scales a picture in one surface into another,
//! or changes its bit depth, without it leaving the GPU.

use std::ffi::{c_int, c_void};
use std::mem::size_of;
use std::ptr;
use std::sync::Arc;

use super::{Display, Surface};
use crate::error::DecodeError;
use crate::ffi::vpp::{self, ColorProperties, PipelineParameter, Rectangle};
use crate::ffi::{self, ConfigAttrib, INVALID_ID, Id, attrib, entrypoint};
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
    /// Where chroma samples sit, as `VA_CHROMA_SITING_*`, and whether samples use the full range,
    /// both before and after.
    pub(crate) siting: u8,
    pub(crate) full_range: bool,
}

/// A session. Dropping it destroys what it made, in reverse; a picture still held keeps its
/// surface.
pub(crate) struct ProcessSession {
    setup: ProcessSetup,
    config: Id,
    context: Id,
    surfaces: Vec<Arc<Surface>>,
    display: Arc<Display>,
}

fn va(call: &'static str, status: ffi::Status) -> Result<(), DecodeError> {
    match status {
        ffi::STATUS_SUCCESS => Ok(()),
        status => Err(DecodeError::Va(call, status)),
    }
}

impl ProcessSession {
    /// Opens a session for `setup` on `display`.
    pub(crate) fn open(display: &Arc<Display>, setup: ProcessSetup) -> Result<Self, DecodeError> {
        let offered = display.entrypoints(vpp::PROFILE_NONE);
        if !offered.is_ok_and(|e| e.contains(&entrypoint::VIDEO_PROC)) {
            return Err(crate::error::unsupported("the driver processes no video"));
        }
        // Whole macroblocks, as an encoder reads them.
        let extent = whole(setup.size);
        let formats = (setup.rt_format, setup.fourcc);
        let count = setup.held + 1;
        let surfaces = Surface::make(display, formats, extent, count)
            .map_err(|status| DecodeError::Va("vaCreateSurfaces", status))?;
        if surfaces.len() != count {
            return Err(DecodeError::Driver("fewer surfaces than asked for"));
        }
        let mut session = Self {
            setup,
            config: INVALID_ID,
            context: INVALID_ID,
            surfaces,
            display: Arc::clone(display),
        };
        session.create(extent)?;
        Ok(session)
    }

    /// What it was opened for.
    pub(crate) fn setup(&self) -> &ProcessSetup {
        &self.setup
    }

    /// Creates the config, and the context for surfaces of `extent`.
    fn create(&mut self, extent: [u32; 2]) -> Result<(), DecodeError> {
        let mut attribs = [ConfigAttrib {
            type_: attrib::RT_FORMAT,
            value: self.setup.rt_format,
        }];
        let d = &self.display;
        // SAFETY: an initialised display; one attribute, read by the driver; the ID is written
        // to a live field.
        va("vaCreateConfig", unsafe {
            (d.f.create_config)(
                d.handle,
                vpp::PROFILE_NONE,
                entrypoint::VIDEO_PROC,
                attribs.as_mut_ptr(),
                1,
                &mut self.config,
            )
        })?;
        let [width, height] = extent.map(|v| c_int::try_from(v).unwrap_or(0));
        let mut targets: Vec<Id> = self.surfaces.iter().map(|s| s.id()).collect();
        let count = c_int::try_from(targets.len()).unwrap_or(0);
        // SAFETY: an initialised display and a config it made; the surfaces are its own, `count`
        // of them, read as hints; the ID is written to a live field.
        va("vaCreateContext", unsafe {
            (d.f.create_context)(
                d.handle,
                self.config,
                width,
                height,
                ffi::PROGRESSIVE,
                targets.as_mut_ptr(),
                count,
                &mut self.context,
            )
        })
    }

    /// Whether a picture put out may be held as well as those that are: there is then a surface
    /// left for the next.
    pub(crate) fn spares(&mut self) -> bool {
        let free = self.surfaces.iter_mut().filter_map(Arc::get_mut).count();
        free > 0
    }

    /// Processes the part `crop` names of the picture in `source`, a surface of the same display:
    /// gives the surface it goes to, not waited for, and how much of that is written, from the top
    /// left. Until it was waited for, nothing may write `source`.
    pub(crate) fn run(
        &mut self,
        source: &Surface,
        crop: &Crop,
    ) -> Result<(Arc<Surface>, [u32; 2]), DecodeError> {
        let free = self
            .surfaces
            .iter_mut()
            .find_map(|s| Arc::get_mut(s).is_some().then(|| Arc::clone(s)));
        let target = free.ok_or(DecodeError::Internal("no surface free to process into"))?;
        va(
            "vaSyncSurface",
            target.settle().err().unwrap_or(ffi::STATUS_SUCCESS),
        )?;
        let size = self.setup.size;
        // A picture kept at its size comes out the same either way, sooner by default.
        let flags = if crop.size == size {
            vpp::FILTER_SCALING_DEFAULT
        } else {
            vpp::FILTER_SCALING_HQ
        };
        let picture = [[crop.origin, crop.size], [[0, 0], size]];
        self.put(source, picture, &target, flags)?;
        target.leave_unwaited();
        // Each in a job of its own: in the picture's, a driver scales the picture differently.
        let filled = edges(crop, size)
            .into_iter()
            .try_for_each(|edge| self.put(source, edge, &target, flags));
        let written = if filled.is_ok() { whole(size) } else { size };
        Ok((target, written))
    }

    /// Submits the processing of an area of `source` into one of `target`: `[from, to]`,
    /// scaled as `filter_flags` says.
    fn put(
        &self,
        source: &Surface,
        [from, to]: [Area; 2],
        target: &Surface,
        filter_flags: u32,
    ) -> Result<(), DecodeError> {
        let (from, to) = (rectangle(from)?, rectangle(to)?);
        let colour = ColorProperties {
            chroma_sample_location: self.setup.siting,
            color_range: if self.setup.full_range {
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
        self.submit(&parameter, target.id())
    }

    /// Hands `parameter` to the driver, to be put into the surface `target`. The regions it points
    /// to are live until this returns.
    fn submit(&self, parameter: &PipelineParameter, target: Id) -> Result<(), DecodeError> {
        let d = &self.display;
        let size = u32::try_from(size_of::<PipelineParameter>()).unwrap_or(0);
        let mut buffer = INVALID_ID;
        // SAFETY: an initialised display and its context; `parameter` is one structure of `size`
        // bytes, which the driver copies and doesn't write; the ID is written to a live local.
        va("vaCreateBuffer", unsafe {
            (d.f.create_buffer)(
                d.handle,
                self.context,
                vpp::PIPELINE_PARAMETER,
                size,
                1,
                ptr::from_ref(parameter).cast::<c_void>().cast_mut(),
                &mut buffer,
            )
        })?;
        // SAFETY: an initialised display, its context and one of its surfaces, which nobody else
        // holds.
        let begun = va("vaBeginPicture", unsafe {
            (d.f.begin_picture)(d.handle, self.context, target)
        });
        let done = begun.and_then(|()| {
            // SAFETY: one buffer made for this context. What it points to, the two regions, is
            // live until after `vaEndPicture`; its other pointers are null.
            let rendered = va("vaRenderPicture", unsafe {
                (d.f.render_picture)(d.handle, self.context, &mut buffer, 1)
            });
            // SAFETY: ends the picture begun above, whether rendering failed or not.
            let ended = va("vaEndPicture", unsafe {
                (d.f.end_picture)(d.handle, self.context)
            });
            rendered.and(ended)
        });
        // SAFETY: the buffer made above, destroyed once, after its picture ended.
        let _ = unsafe { (d.f.destroy_buffer)(d.handle, buffer) };
        done
    }
}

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
        // Those still held are waited for by whoever holds them.
        for surface in self.surfaces.iter_mut().filter_map(Arc::get_mut) {
            let _ = surface.settle();
        }
        let d = &self.display;
        // SAFETY: each object was made on this display, is destroyed once, the context before its
        // config, and only if it was made; the driver has finished with the surfaces.
        unsafe {
            if self.context != INVALID_ID {
                let _ = (d.f.destroy_context)(d.handle, self.context);
            }
            if self.config != INVALID_ID {
                let _ = (d.f.destroy_config)(d.handle, self.config);
            }
        }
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
