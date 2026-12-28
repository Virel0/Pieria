//! Changing decoded pictures' size or bit depth on the GPU that decoded them, with the driver's
//! video processing.

use pieria_core::Limits;

use crate::error::{DecodeError, unsupported};
use crate::ffi::vpp::siting;
use crate::ffi::{FOURCC_NV12, FOURCC_P010, rt_format};
use crate::lent::Picture;
use crate::readback::Crop;
use crate::slots::spares;
use crate::sys::{Colour, ProcessSession, ProcessSetup, Session};

mod host;

pub use host::HostProcessor;

/// How a decoder's pictures are processed ([`crate::H264Decoder::set_process`]). Colours stay as
/// they are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Process {
    /// The size to put pictures out at; none keeps each picture's.
    pub size: Option<[u32; 2]>,
    /// The bit depth to put pictures out at, 8 or 10; none keeps the stream's.
    pub bit_depth: Option<u8>,
    /// Where the stream's chroma samples sit, before and after: H.265's
    /// `chroma_sample_loc_type` (Rec. ITU-T H.265, E.3.1), or H.264's. An H.264 or H.265 picture's
    /// own sequence says, for it, in place of this and of `full_range`.
    pub chroma_location: u8,
    /// Whether samples use the full range.
    pub full_range: bool,
}

/// What a decoder processes its pictures with: what was asked for, and the session open for
/// pictures of the last one's size.
pub(crate) struct Processor {
    wanted: Process,
    session: Option<ProcessSession>,
}

impl Processor {
    pub(crate) fn new(wanted: Process) -> Self {
        Self {
            wanted,
            session: None,
        }
    }

    /// Takes what pictures to come are processed as.
    pub(crate) fn set(&mut self, wanted: Process) {
        self.wanted = wanted;
    }

    /// Processes the part `crop` names of the picture in `session`'s `slot`, with the chroma
    /// location and range its sequence `said`, if it did, and with `held` others held at most,
    /// fewer where `limits` leave no room. Opening for the first picture, or for one of another
    /// size, is refused as unsupported where the driver does.
    pub(crate) fn run(
        &mut self,
        session: &mut Session,
        (slot, crop, said): (usize, &Crop, Option<(u8, bool)>),
        (held, limits): (usize, &Limits),
    ) -> Result<Picture, DecodeError> {
        let (mut setup, out) = setup(&self.wanted, crop, held)?;
        let sample_bytes = if setup.fourcc == FOURCC_P010 { 2 } else { 1 };
        setup.held = spares(limits, (setup.size, sample_bytes), held);
        let colour = colour(&match said {
            Some((chroma_location, full_range)) => Process {
                chroma_location,
                full_range,
                ..self.wanted
            },
            None => self.wanted,
        });
        // A decoder that starts over for a larger picture does so on a display of its own.
        let on = session.display();
        let fits = |s: &&mut ProcessSession| *s.setup() == setup && s.is_on(on);
        if let Some(open) = self.session.as_mut().filter(fits) {
            let (surface, written) = session.process(slot, (crop, colour), open)?;
            return Ok(Picture::new(surface, out, written));
        }
        // Pictures the old session made may still be lent, and not done: it waits for them.
        self.session = None;
        let mut opened = ProcessSession::open(session.display(), setup).map_err(refused)?;
        let made = session.process(slot, (crop, colour), &mut opened);
        let (surface, written) = made.map_err(refused)?;
        let mut picture = Picture::new(surface, out, written);
        // A driver may take the job and fail it, which only waiting shows.
        picture.wait().map_err(refused)?;
        self.session = Some(opened);
        Ok(picture)
    }

    /// Whether the picture just put out may be held rather than read out at once.
    pub(crate) fn spares(&mut self) -> bool {
        self.session.as_mut().is_some_and(ProcessSession::spares)
    }
}

/// Opens a session for `wanted` of pictures cropped to `crop` beside `session`, and closes it: the
/// error is what the first picture would fail with, if the driver refuses the session.
pub(crate) fn opens(session: &Session, wanted: &Process, crop: &Crop) -> Result<(), DecodeError> {
    let (setup, _) = setup(wanted, crop, 0)?;
    let opened = ProcessSession::open(session.display(), setup);
    opened.map(drop).map_err(refused)
}

/// What a driver that didn't process the first picture says: it doesn't here.
fn refused(e: DecodeError) -> DecodeError {
    match e {
        DecodeError::Va(..) | DecodeError::Driver(_) => {
            unsupported(format!("processing pictures: {e}"))
        }
        e => e,
    }
}

/// What a session is opened with for pictures cropped to `crop`, and what comes out.
fn setup(wanted: &Process, crop: &Crop, held: usize) -> Result<(ProcessSetup, Crop), DecodeError> {
    let size = wanted.size.unwrap_or(crop.size);
    if size.iter().any(|&v| v == 0 || v % 2 != 0) {
        return Err(unsupported("processing pictures to an odd size"));
    }
    let depth = wanted
        .bit_depth
        .unwrap_or(if crop.bytes == 2 { 10 } else { 8 });
    let (rt_format, fourcc, bytes) = match depth {
        8 => (rt_format::YUV420, FOURCC_NV12, 1),
        10 => (rt_format::YUV420_10, FOURCC_P010, 2),
        _ => return Err(unsupported("a bit depth other than 8 or 10")),
    };
    let setup = ProcessSetup {
        size,
        rt_format,
        fourcc,
        held,
    };
    let out = Crop {
        origin: [0, 0],
        size,
        bytes,
    };
    Ok((setup, out))
}

/// The colour of the pictures `wanted` is for.
fn colour(wanted: &Process) -> Colour {
    Colour {
        siting: place(wanted.chroma_location),
        full_range: wanted.full_range,
    }
}

/// `VA_CHROMA_SITING_*` for a `chroma_sample_loc_type`; type 0, the default, where it names none.
fn place(location: u8) -> u8 {
    match location {
        1 => siting::CENTER | siting::MIDDLE,
        2 => siting::LEFT | siting::TOP,
        3 => siting::CENTER | siting::TOP,
        4 => siting::LEFT | siting::BOTTOM,
        5 => siting::CENTER | siting::BOTTOM,
        _ => siting::LEFT | siting::MIDDLE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop(size: [u32; 2], bytes: usize) -> Crop {
        Crop {
            origin: [0, 0],
            size,
            bytes: bytes as _,
        }
    }

    #[test]
    fn keeps_what_isnt_asked_for() {
        let (s, out) = setup(&Process::default(), &crop([1920, 1080], 2), 3).unwrap();
        assert_eq!((s.size, s.fourcc, s.held), ([1920, 1080], FOURCC_P010, 3));
        assert_eq!(out, crop([1920, 1080], 2));
    }

    #[test]
    fn puts_out_the_size_and_depth_asked_for() {
        let wanted = Process {
            size: Some([1280, 720]),
            bit_depth: Some(8),
            chroma_location: 2,
            full_range: true,
        };
        let (s, out) = setup(&wanted, &crop([1920, 1080], 2), 0).unwrap();
        assert_eq!((s.rt_format, s.fourcc), (rt_format::YUV420, FOURCC_NV12));
        let c = colour(&wanted);
        assert_eq!((c.siting, c.full_range), (0x05, true));
        assert_eq!(out, crop([1280, 720], 1));
    }

    #[test]
    fn colour_alone_opens_no_other_session() {
        let crop = crop([1920, 1080], 1);
        let of = |chroma_location, full_range| {
            let wanted = Process {
                size: Some([640, 360]),
                chroma_location,
                full_range,
                ..Process::default()
            };
            setup(&wanted, &crop, 2).unwrap().0
        };
        assert_eq!(of(0, false), of(2, true));
        assert_eq!([place(0), place(2), place(9)], [0x06, 0x05, 0x06]);
    }

    #[test]
    fn refuses_what_no_surface_holds() {
        for (size, bit_depth) in [([1281, 720], 8), ([0, 720], 8), ([1280, 720], 12)] {
            let wanted = Process {
                size: Some(size),
                bit_depth: Some(bit_depth),
                ..Process::default()
            };
            let refused = setup(&wanted, &crop([1920, 1080], 1), 0);
            assert!(matches!(refused, Err(DecodeError::Unsupported(_))));
        }
    }
}
