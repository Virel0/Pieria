//! Pictures from host memory, decoded on the processor, changed by the driver's video processing as a
//! decoder's own pictures are: each is copied into a surface and processed from there into another,
//! which an encoder on the same device may take.

use std::sync::Arc;

use pieria_core::Limits;

use super::{Process, colour, refused, setup};
use crate::Vaapi;
use crate::encode::error::EncodeError;
use crate::error::{DecodeError, unsupported};
use crate::ffi::{FOURCC_NV12, FOURCC_P010, rt_format};
use crate::lent::Picture;
use crate::open::{Refusal, display, first_that_works, numbered};
use crate::readback::Crop;
use crate::slots::spares;
use crate::sys::{Display, ProcessSession, Surface, Writer, Written};

/// How many surfaces pictures are copied into: one is held until the picture made from it was
/// waited for, and the next is written meanwhile. Without a free one the caller waits for the
/// driver, never for the encoder.
const SOURCES: usize = 3;

/// Processes pictures from host memory on one render node.
pub struct HostProcessor {
    display: Arc<Display>,
    wanted: Process,
    /// How many of the pictures made may be held at once by who takes them.
    held: usize,
    limits: Limits,
    session: Option<Opened>,
}

/// The session for pictures of one size and depth, and the surfaces they are copied into.
struct Opened {
    /// The pictures copied in, and what is made of them.
    given: Crop,
    made: Crop,
    session: ProcessSession,
    sources: Vec<Arc<Surface>>,
    writer: Writer,
    /// Whether a picture came out whole.
    proven: bool,
}

impl HostProcessor {
    /// As [`Vaapi::host_processor`] says.
    pub(crate) fn open(
        vaapi: &Vaapi,
        device: Option<usize>,
        (size, bit_depth): ([u32; 2], u8),
        (wanted, held, limits): (Process, usize, &Limits),
    ) -> Result<Self, DecodeError> {
        let given = given(size, bit_depth)?;
        first_that_works(numbered(vaapi, device)?, |index| {
            let display = display(vaapi, index)?;
            Self::on(Arc::new(display), given, (wanted, held), limits).map_err(Refusal::Driver)
        })
    }

    /// On `display`, with a session open for pictures `given`.
    pub(crate) fn on(
        display: Arc<Display>,
        given: Crop,
        (wanted, held): (Process, usize),
        limits: &Limits,
    ) -> Result<Self, DecodeError> {
        let mut host = Self {
            display,
            wanted,
            held,
            limits: *limits,
            session: None,
        };
        host.session = Some(host.opened(given)?);
        Ok(host)
    }

    /// Processes `picture`, of `size` at `bit_depth` bits, NV12 or P010 without padding, as
    /// `process` says. It may be held if [`HostProcessor::spares`] says so then, and is otherwise
    /// to be read out and dropped before the next.
    pub fn picture(
        &mut self,
        picture: &[u8],
        (size, bit_depth): ([u32; 2], u8),
        process: Process,
    ) -> Result<Picture, DecodeError> {
        self.wanted = process;
        let given = given(size, bit_depth)?;
        if picture.len() as u64 != given.len() {
            return Err(DecodeError::Internal("a picture of another length"));
        }
        let (setup, made) = setup(&process, &given, self.held)?;
        let same = |o: &Opened| {
            let open = o.session.setup();
            let formats = (open.rt_format, open.fourcc) == (setup.rt_format, setup.fourcc);
            (o.given, o.made) == (given, made) && formats && open.held >= self.most(&made)
        };
        if !self.session.as_ref().is_some_and(same) {
            // It waits for the pictures it made that are still held.
            self.session = None;
            self.session = Some(self.opened(given)?);
        }
        let Some(opened) = self.session.as_mut() else {
            return Err(DecodeError::Internal("no session to process with"));
        };
        opened.run(picture, &process)
    }

    /// Whether the picture just made may be held rather than read out at once.
    pub fn spares(&mut self) -> bool {
        (self.session.as_mut()).is_some_and(|o| o.session.spares())
    }

    /// How many of the pictures `made` may be held at once within the limits.
    fn most(&self, made: &Crop) -> usize {
        spares(&self.limits, (made.size, made.bytes.into()), self.held)
    }

    fn opened(&self, given: Crop) -> Result<Opened, DecodeError> {
        let (mut setup, made) = setup(&self.wanted, &given, self.held)?;
        setup.held = self.most(&made);
        let session = ProcessSession::open(&self.display, setup).map_err(refused)?;
        // Taken to 8 bits on their way in where the driver would do it: half as much to copy.
        let narrowed = (given.bytes, made.bytes) == (2, 1);
        let (rt_format, fourcc, sample_bytes) = match given.bytes {
            2 if !narrowed => (rt_format::YUV420_10, FOURCC_P010, 2),
            _ => (rt_format::YUV420, FOURCC_NV12, 1),
        };
        let count = spares(&self.limits, (given.size, sample_bytes.into()), SOURCES).max(1);
        let formats = (rt_format, fourcc);
        let sources = Surface::make(&self.display, formats, given.size, count)
            .map_err(|status| refused(DecodeError::Va("vaCreateSurfaces", status)))?;
        let writer = Written {
            fourcc,
            size: given.size,
            coded: given.size,
            sample_bytes,
            narrowed,
        };
        Ok(Opened {
            given,
            made,
            session,
            sources,
            writer: Writer::new(&self.display, writer),
            proven: false,
        })
    }
}

impl Opened {
    fn run(&mut self, picture: &[u8], process: &Process) -> Result<Picture, DecodeError> {
        let source = self.source()?;
        self.writer.write(&source, picture).map_err(unwritten)?;
        self.process(source, process)
    }

    /// Processes the picture in `source`.
    fn process(&mut self, source: Arc<Surface>, process: &Process) -> Result<Picture, DecodeError> {
        let ran = self.session.run(&source, &self.given, colour(process));
        drop(source);
        let made = |(surface, written)| Picture::new(surface, self.made, written);
        if self.proven {
            return ran.map(made);
        }
        // A driver may take the job and fail it, which only waiting shows.
        let mut picture = ran.map(made).map_err(refused)?;
        picture.wait().map_err(refused)?;
        self.proven = true;
        Ok(picture)
    }

    /// A surface no job reads: the pictures made from the others are waited for where there's none.
    fn source(&mut self) -> Result<Arc<Surface>, DecodeError> {
        if let Some(free) = self.free() {
            return Ok(free);
        }
        self.session.settle();
        (self.free()).ok_or(DecodeError::Internal(
            "no surface free to copy a picture into",
        ))
    }

    fn free(&mut self) -> Option<Arc<Surface>> {
        let mut sources = self.sources.iter_mut();
        sources.find_map(|s| Arc::get_mut(s).is_some().then(|| Arc::clone(s)))
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.session.settle();
        // Held by a job still, where the driver won't say that it's over.
        let copying = (self.sources.iter_mut()).any(|s| Arc::get_mut(s).is_none());
        self.writer.close(copying);
    }
}

/// Pictures of `size` at `bit_depth` bits, whole.
fn given(size: [u32; 2], bit_depth: u8) -> Result<Crop, DecodeError> {
    if size.iter().any(|&v| v == 0 || v % 2 != 0) {
        return Err(unsupported("processing pictures of an odd size"));
    }
    let bytes = match bit_depth {
        8 => 1,
        10 => 2,
        _ => return Err(unsupported("a bit depth other than 8 or 10")),
    };
    Ok(Crop {
        origin: [0, 0],
        size,
        bytes,
    })
}

/// Why a picture couldn't be copied into its surface.
fn unwritten(e: EncodeError) -> DecodeError {
    match e {
        EncodeError::Va(call, status) => DecodeError::Va(call, status),
        EncodeError::Driver(what) => DecodeError::Driver(what),
        EncodeError::Limit(e) => DecodeError::Limit(e),
        _ => DecodeError::Internal("a picture that can't be copied into its surface"),
    }
}

#[cfg(test)]
mod tests;
