//! An encoding session on one display: its config, context, surfaces and coded buffers, the
//! buffers each picture is encoded with, and the pictures' way in and bitstreams' way out.

use std::ffi::{c_int, c_void};
use std::mem::size_of;
use std::ptr;
use std::sync::Arc;

use pieria_core::Limits;

use super::Display;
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

/// An encoding session. Dropping it waits for the driver, then destroys what it made, in
/// reverse, then lets go of the pictures lent to it and its display.
pub(crate) struct EncodeSession {
    setup: EncodeSetup,
    config: Id,
    context: Id,
    /// The source surfaces, one per slot, then the reconstructed pictures', one more.
    surfaces: Vec<Id>,
    coded: Vec<Id>,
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
    // Declared last: let go of after `drop` has destroyed everything made on it.
    display: Arc<Display>,
}

/// A structure libva takes in a parameter buffer: plain `#[repr(C)]` data translated from its
/// headers, whose bytes a driver reads as the C structure.
trait Plain: Copy {}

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

/// Buffers created for one picture, destroyed when it is dropped.
struct Buffers<'a> {
    display: &'a Display,
    ids: Vec<Id>,
}

impl Drop for Buffers<'_> {
    fn drop(&mut self) {
        for &id in &self.ids {
            // SAFETY: a buffer this display created for the session's context, destroyed once;
            // the picture it was rendered into has ended, and drivers keep what they still read.
            let _ = unsafe { (self.display.f.destroy_buffer)(self.display.handle, id) };
        }
    }
}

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
        let mut session = Self {
            setup,
            config: INVALID_ID,
            context: INVALID_ID,
            surfaces: Vec::new(),
            coded: Vec::new(),
            upload: io::Upload::Untried,
            lent: (0..setup.slots).map(|_| None).collect(),
            unpadded: false,
            copied: Vec::new(),
            limits: *limits,
            display,
        };
        session.create_config()?;
        session.create_surfaces()?;
        session.create_context()?;
        session.create_coded()?;
        Ok(session)
    }

    fn create_config(&mut self) -> Result<(), EncodeError> {
        let s = &self.setup;
        let mut attribs = [
            ConfigAttrib {
                type_: attrib::RT_FORMAT,
                value: s.rt_format,
            },
            ConfigAttrib {
                type_: enc_attrib::RATE_CONTROL,
                value: s.rate_control,
            },
            ConfigAttrib {
                type_: enc_attrib::PACKED_HEADERS,
                value: s.packed_headers,
            },
        ];
        let count = c_int::try_from(attribs.len()).unwrap_or(0);
        let d = &self.display;
        // SAFETY: an initialised display; `attribs` holds `count` attributes the driver reads;
        // the ID is written to a live field.
        va("vaCreateConfig", unsafe {
            (d.f.create_config)(
                d.handle,
                s.profile,
                s.entrypoint,
                attribs.as_mut_ptr(),
                count,
                &mut self.config,
            )
        })
    }

    fn create_surfaces(&mut self) -> Result<(), EncodeError> {
        let [width, height] = self.setup.coded;
        // Each slot's source surface, then a reconstruction for every picture in flight and one
        // for the reference of the oldest.
        let total = 2 * self.setup.slots + 1;
        let count = u32::try_from(total).map_err(|_| EncodeError::Invalid("too many surfaces"))?;
        let mut surfaces = vec![INVALID_ID; total];
        let d = &self.display;
        // SAFETY: an initialised display; `surfaces` has room for the `count` IDs written, and
        // no attributes are passed.
        let status = unsafe {
            (d.f.create_surfaces)(
                d.handle,
                self.setup.rt_format,
                width,
                height,
                surfaces.as_mut_ptr(),
                count,
                ptr::null_mut(),
                0,
            )
        };
        va("vaCreateSurfaces", status)?;
        let made = surfaces.iter().all(|&s| s != INVALID_ID);
        self.surfaces = surfaces;
        if !made {
            return Err(EncodeError::Driver("fewer surfaces than asked for"));
        }
        Ok(())
    }

    fn create_context(&mut self) -> Result<(), EncodeError> {
        let [width, height] = self.setup.coded.map(|v| c_int::try_from(v).unwrap_or(0));
        let count = c_int::try_from(self.surfaces.len()).unwrap_or(0);
        let d = &self.display;
        // SAFETY: an initialised display and a config it made; the surfaces are its own,
        // `count` of them; the ID is written to a live field.
        va("vaCreateContext", unsafe {
            (d.f.create_context)(
                d.handle,
                self.config,
                width,
                height,
                ffi::PROGRESSIVE,
                self.surfaces.as_mut_ptr(),
                count,
                &mut self.context,
            )
        })
    }

    fn create_coded(&mut self) -> Result<(), EncodeError> {
        for _ in 0..self.setup.slots {
            let mut id = INVALID_ID;
            let d = &self.display;
            // SAFETY: an initialised display and its context; no data is given, so the driver
            // allocates the buffer's `coded_capacity` bytes itself; the ID is written to a live
            // local.
            va("vaCreateBuffer", unsafe {
                (d.f.create_buffer)(
                    d.handle,
                    self.context,
                    buffer::CODED,
                    self.setup.coded_capacity,
                    1,
                    ptr::null_mut(),
                    &mut id,
                )
            })?;
            self.coded.push(id);
        }
        Ok(())
    }

    /// The source surface of `slot`.
    fn source(&self, slot: usize) -> Result<Id, EncodeError> {
        self.surfaces
            .get(slot)
            .copied()
            .filter(|_| slot < self.setup.slots)
            .ok_or(EncodeError::Invalid("a slot past the encoder's"))
    }

    /// The surface reconstruction `index` (0 to the slots' count) goes to.
    pub(crate) fn reconstructed(&self, index: usize) -> Id {
        let at = self.setup.slots + index % (self.setup.slots + 1);
        self.surfaces.get(at).copied().unwrap_or(INVALID_ID)
    }

    /// The coded buffer of `slot`.
    pub(crate) fn coded(&self, slot: usize) -> Id {
        self.coded.get(slot).copied().unwrap_or(INVALID_ID)
    }

    /// How many pictures may be in flight.
    pub(crate) fn slots(&self) -> usize {
        self.setup.slots
    }

    /// Creates a buffer of `kind` holding `item`, or `bytes` where given.
    fn buffer<T: Plain>(
        &self,
        kind: i32,
        item: &T,
        made: &mut Buffers<'_>,
    ) -> Result<(), EncodeError> {
        let size = u32::try_from(size_of::<T>()).unwrap_or(0);
        self.raw_buffer(kind, ptr::from_ref(item).cast::<c_void>(), size, made)
    }

    fn raw_buffer(
        &self,
        kind: i32,
        data: *const c_void,
        size: u32,
        made: &mut Buffers<'_>,
    ) -> Result<(), EncodeError> {
        let mut id = INVALID_ID;
        let d = &self.display;
        // SAFETY: an initialised display and its context; `data` points to `size` bytes of plain
        // data, live during the call, which the driver copies and doesn't write; the ID is
        // written to a live local.
        va("vaCreateBuffer", unsafe {
            (d.f.create_buffer)(
                d.handle,
                self.context,
                kind,
                size,
                1,
                data.cast_mut(),
                &mut id,
            )
        })?;
        made.ids.push(id);
        Ok(())
    }

    /// Creates the buffers `param` stands for.
    fn param_buffers(&self, param: &Param, made: &mut Buffers<'_>) -> Result<(), EncodeError> {
        match param {
            Param::H264Sequence(p) => self.buffer(buffer::SEQUENCE_PARAMETER, &**p, made),
            Param::H264Picture(p) => self.buffer(buffer::PICTURE_PARAMETER, &**p, made),
            Param::H264Slice(p) => self.buffer(buffer::SLICE_PARAMETER, &**p, made),
            Param::HevcSequence(p) => self.buffer(buffer::SEQUENCE_PARAMETER, &**p, made),
            Param::HevcPicture(p) => self.buffer(buffer::PICTURE_PARAMETER, &**p, made),
            Param::HevcSlice(p) => self.buffer(buffer::SLICE_PARAMETER, &**p, made),
            Param::RateControl(p) => self.buffer(buffer::MISC_PARAMETER, p, made),
            Param::FrameRate(p) => self.buffer(buffer::MISC_PARAMETER, p, made),
            Param::Hrd(p) => self.buffer(buffer::MISC_PARAMETER, p, made),
            Param::QualityLevel(p) => self.buffer(buffer::MISC_PARAMETER, p, made),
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
                self.buffer(buffer::PACKED_HEADER_PARAMETER, &header, made)?;
                let size = u32::try_from(data.len())
                    .map_err(|_| EncodeError::Invalid("a packed header past 4 GiB"))?;
                let bytes = data.as_ptr().cast::<c_void>();
                self.raw_buffer(buffer::PACKED_HEADER_DATA, bytes, size, made)
            }
        }
    }

    /// Encodes the picture in `slot`, lent or in its source surface, with `params`.
    pub(crate) fn encode(&mut self, slot: usize, params: &[Param]) -> Result<(), EncodeError> {
        let source = self.input(slot)?;
        let mut made = Buffers {
            display: &self.display,
            ids: Vec::with_capacity(2 * params.len()),
        };
        for param in params {
            self.param_buffers(param, &mut made)?;
        }
        let count = c_int::try_from(made.ids.len()).unwrap_or(0);
        let d = &self.display;
        // The decoder may wait for a surface it lent at any time, but not until this has ended.
        let lent = self.lent.get(slot).and_then(Option::as_ref);
        let _claim = lent.map(|picture| picture.surface().claim());
        // SAFETY: an initialised display, its context and a surface of the display's, the
        // session's own or one held while it's lent (`lent`).
        va("vaBeginPicture", unsafe {
            (d.f.begin_picture)(d.handle, self.context, source)
        })?;
        // SAFETY: the buffers were made for this context, `count` of them; the driver reads the
        // list during the call.
        let rendered = va("vaRenderPicture", unsafe {
            (d.f.render_picture)(d.handle, self.context, made.ids.as_mut_ptr(), count)
        });
        // SAFETY: ends the picture begun above, whether rendering failed or not, so the context
        // is ready for the next.
        let ended = va("vaEndPicture", unsafe {
            (d.f.end_picture)(d.handle, self.context)
        });
        rendered.and(ended)
    }
}

impl Drop for EncodeSession {
    fn drop(&mut self) {
        for picture in self.lent.iter_mut().flatten() {
            let _ = picture.wait();
        }
        let d = &self.display;
        // SAFETY: each object was made on this display, is destroyed once, after what was made
        // from it (the coded buffers and the image before the context, the context before the
        // surfaces and its config), and only if it was made. Waiting on each source surface
        // first lets the driver finish every picture in flight.
        unsafe {
            for &s in &self.surfaces {
                let _ = (d.f.sync_surface)(d.handle, s);
            }
            for &b in &self.coded {
                let _ = (d.f.destroy_buffer)(d.handle, b);
            }
            if let io::Upload::Own(image) = self.upload {
                let _ = (d.f.destroy_image)(d.handle, image.image_id);
            }
            if self.context != INVALID_ID {
                let _ = (d.f.destroy_context)(d.handle, self.context);
            }
            if !self.surfaces.is_empty() {
                let count = c_int::try_from(self.surfaces.len()).unwrap_or(0);
                let _ = (d.f.destroy_surfaces)(d.handle, self.surfaces.as_mut_ptr(), count);
            }
            if self.config != INVALID_ID {
                let _ = (d.f.destroy_config)(d.handle, self.config);
            }
        }
    }
}
