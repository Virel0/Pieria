//! An encoding session on one display: its config, context, surfaces and coded buffers, the
//! buffers each picture is encoded with, and the pictures' way in and bitstreams' way out.

use std::sync::Arc;

use pieria_core::Limits;

use super::context::{Buffers, Config, Context, Failed, Plain, Uses};
use super::surface::finish;
use super::{Display, Surface};
use crate::encode::error::EncodeError;
use crate::encode::params::Param;
use crate::ffi::enc::{
    Misc, MiscFrameRate, MiscHrd, MiscQualityLevel, MiscRateControl, PackedHeaderParameter,
    attrib as enc_attrib, buffer,
};
use crate::ffi::enc_h264::{PictureParameter, SequenceParameter, SliceParameter};
use crate::ffi::enc_hevc;
use crate::ffi::{self, ConfigAttrib, INVALID_ID, Id, attrib};
use crate::lent::Picture;

mod io;

/// What an encoding session is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EncodeSetup {
    /// The `VAProfile` and `VAEntrypoint`.
    pub(crate) profile: i32,
    pub(crate) entrypoint: i32,
    /// The `VA_RT_FORMAT_*` of the surfaces, and the image format pictures are uploaded in.
    pub(crate) rt_format: u32,
    pub(crate) fourcc: u32,
    /// The `VA_RC_*` mode and `VA_ENC_PACKED_HEADER_*` bits the config is created with.
    pub(crate) rate_control: u32,
    pub(crate) packed_headers: u32,
    /// The pictures' size, and the size they're encoded at.
    pub(crate) size: [u32; 2],
    pub(crate) coded: [u32; 2],
    /// Bytes per sample: 1 for NV12, 2 for P010.
    pub(crate) sample_bytes: u32,
    /// How many pictures may be in flight: a source surface and a coded buffer each.
    pub(crate) slots: usize,
    /// The bytes of each coded buffer.
    pub(crate) coded_capacity: u32,
}

/// An encoding session. Dropping it waits for its jobs, then lets go of what it made. The driver's
/// part goes in this order, whatever the order here: its buffers, its context, then its surfaces
/// and those lent to it, which the context keeps, then its display.
pub(crate) struct EncodeSession {
    setup: EncodeSetup,
    context: Arc<Context>,
    /// The source surfaces, one per slot: none until a picture is first copied in.
    sources: Vec<Arc<Surface>>,
    /// The reconstructed pictures', one more than the slots.
    reconstructed: Vec<Arc<Surface>>,
    coded: Vec<Arc<Buffers>>,
    /// How pictures go in: through an image derived from the surface, or one of Pieria's.
    upload: io::Upload,
    /// The picture lent that each slot encodes from in place of its source surface, held until
    /// its bitstream has been read.
    lent: Vec<Option<Picture>>,
    /// Whether pictures lent can't be padded in their surfaces, once the driver refused.
    unpadded: bool,
    /// Where a picture lent that can't be encoded where it is goes on its way in.
    copied: Vec<u8>,
    limits: Limits,
    display: Arc<Display>,
}

impl Plain for SequenceParameter {}
impl Plain for PictureParameter {}
impl Plain for SliceParameter {}
impl Plain for enc_hevc::SequenceParameter {}
impl Plain for enc_hevc::PictureParameter {}
impl Plain for enc_hevc::SliceParameter {}
impl Plain for PackedHeaderParameter {}
impl Plain for Misc<MiscRateControl> {}
impl Plain for Misc<MiscFrameRate> {}
impl Plain for Misc<MiscHrd> {}
impl Plain for Misc<MiscQualityLevel> {}

pub(super) fn va(call: &'static str, status: ffi::Status) -> Result<(), EncodeError> {
    match status {
        ffi::STATUS_SUCCESS => Ok(()),
        status => Err(EncodeError::Va(call, status)),
    }
}

impl EncodeSession {
    /// Opens a session for `setup` on `display`.
    pub(crate) fn open(
        display: Arc<Display>,
        setup: EncodeSetup,
        limits: &Limits,
    ) -> Result<Self, EncodeError> {
        let mut attribs = [
            ConfigAttrib {
                type_: attrib::RT_FORMAT,
                value: setup.rt_format,
            },
            ConfigAttrib {
                type_: enc_attrib::RATE_CONTROL,
                value: setup.rate_control,
            },
            ConfigAttrib {
                type_: enc_attrib::PACKED_HEADERS,
                value: setup.packed_headers,
            },
        ];
        let does = (setup.profile, setup.entrypoint);
        let config = Config::new(&display, does, &mut attribs).map_err(failed)?;
        // One for every picture in flight, and one for the reference of the oldest.
        let reconstructed = surfaces(&display, &setup, setup.slots + 1)?;
        let flag = ffi::PROGRESSIVE;
        let context = Context::new(config, setup.coded, flag, &reconstructed).map_err(failed)?;
        let mut session = Self {
            setup,
            context,
            sources: Vec::new(),
            reconstructed,
            coded: Vec::new(),
            upload: io::Upload::Untried,
            lent: (0..setup.slots).map(|_| None).collect(),
            unpadded: false,
            copied: Vec::new(),
            limits: *limits,
            display,
        };
        session.create_coded()?;
        Ok(session)
    }

    fn create_coded(&mut self) -> Result<(), EncodeError> {
        for _ in 0..self.setup.slots {
            let size = self.setup.coded_capacity;
            let made = Buffers::empty(&self.context, buffer::CODED, size).map_err(failed)?;
            self.coded.push(Arc::new(made));
        }
        Ok(())
    }

    /// The source surface of `slot`, made with the others' the first time one is needed: pictures
    /// lent are encoded from their own.
    fn source(&mut self, slot: usize) -> Result<Arc<Surface>, EncodeError> {
        if self.sources.is_empty() {
            self.sources = surfaces(&self.display, &self.setup, self.setup.slots)?;
        }
        (self.sources.get(slot).map(Arc::clone))
            .ok_or(EncodeError::Invalid("a slot past the encoder's"))
    }

    /// The surface reconstruction `index` (0 to the slots' count) goes to.
    pub(crate) fn reconstructed(&self, index: usize) -> Id {
        let at = index % (self.setup.slots + 1);
        self.reconstructed.get(at).map_or(INVALID_ID, |s| s.id())
    }

    /// The coded buffer of `slot`.
    pub(crate) fn coded(&self, slot: usize) -> Id {
        self.coded.get(slot).map_or(INVALID_ID, |b| b.id())
    }

    /// How many pictures may be in flight.
    pub(crate) fn slots(&self) -> usize {
        self.setup.slots
    }

    /// Adds the buffers `param` stands for to `made`.
    fn param_buffers(param: &Param, made: &mut Buffers) -> Result<(), Failed> {
        use std::slice::from_ref;
        match param {
            Param::H264Sequence(p) => made.add(buffer::SEQUENCE_PARAMETER, from_ref(&**p)),
            Param::H264Picture(p) => made.add(buffer::PICTURE_PARAMETER, from_ref(&**p)),
            Param::H264Slice(p) => made.add(buffer::SLICE_PARAMETER, from_ref(&**p)),
            Param::HevcSequence(p) => made.add(buffer::SEQUENCE_PARAMETER, from_ref(&**p)),
            Param::HevcPicture(p) => made.add(buffer::PICTURE_PARAMETER, from_ref(&**p)),
            Param::HevcSlice(p) => made.add(buffer::SLICE_PARAMETER, from_ref(&**p)),
            Param::RateControl(p) => made.add(buffer::MISC_PARAMETER, from_ref(p)),
            Param::FrameRate(p) => made.add(buffer::MISC_PARAMETER, from_ref(p)),
            Param::Hrd(p) => made.add(buffer::MISC_PARAMETER, from_ref(p)),
            Param::QualityLevel(p) => made.add(buffer::MISC_PARAMETER, from_ref(p)),
            Param::Packed {
                kind,
                data,
                bits,
                emulation_prevented,
            } => {
                let header = PackedHeaderParameter {
                    type_: *kind,
                    bit_length: *bits,
                    has_emulation_bytes: u8::from(*emulation_prevented),
                    ..PackedHeaderParameter::default()
                };
                made.add(buffer::PACKED_HEADER_PARAMETER, from_ref(&header))?;
                made.add_bytes(buffer::PACKED_HEADER_DATA, data)
            }
        }
    }

    /// Encodes the picture in `slot`, lent or in its source surface, with `params`.
    pub(crate) fn encode(&mut self, slot: usize, params: &[Param]) -> Result<(), EncodeError> {
        let source = self.input(slot)?;
        let mut made = Buffers::new(&self.context);
        for param in params {
            Self::param_buffers(param, &mut made).map_err(failed)?;
        }
        let uses = Uses {
            reads: self.reconstructed.iter().map(Arc::clone).collect(),
            _writes: self.coded.get(slot).map(Arc::clone),
        };
        made.submit(&source, uses).map_err(failed)
    }
}

/// `count` surfaces of the size `setup` encodes at.
fn surfaces(
    display: &Arc<Display>,
    setup: &EncodeSetup,
    count: usize,
) -> Result<Vec<Arc<Surface>>, EncodeError> {
    let formats = (setup.rt_format, setup.fourcc);
    let made = Surface::make(display, formats, setup.coded, count)
        .map_err(|status| EncodeError::Va("vaCreateSurfaces", status))?;
    if made.len() == count {
        Ok(made)
    } else {
        Err(EncodeError::Driver("fewer surfaces than asked for"))
    }
}

fn failed((call, status): Failed) -> EncodeError {
    EncodeError::Va(call, status)
}

impl Drop for EncodeSession {
    fn drop(&mut self) {
        let lent = self.lent.iter().flatten().map(Picture::surface);
        let own = self.sources.iter().chain(&self.reconstructed);
        finish(lent.chain(own));
        let copying = self.sources.iter().any(|s| s.unfinished());
        if let (false, io::Upload::Own(image)) = (copying, &self.upload) {
            let d = &self.display;
            // SAFETY: an image made on this display, destroyed once; every job on the surfaces it
            // was copied to is over.
            let _ = unsafe { (d.f.destroy_image)(d.handle, image.image_id) };
        }
    }
}
