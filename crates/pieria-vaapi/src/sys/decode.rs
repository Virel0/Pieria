//! A decoding session on one display: its config, context and surfaces, the buffers each
//! picture is decoded from, and copying decoded pictures out.

use std::ffi::{c_int, c_void};
use std::mem::size_of;
use std::sync::Arc;

use pieria_core::Limits;

use super::{Display, Reader, Surface};
use crate::error::DecodeError;
use crate::ffi::{self, ConfigAttrib, INVALID_ID, Id, attrib, buffer, entrypoint};
use crate::slots::Slots;

/// A structure libva takes in a buffer: plain `#[repr(C)]` data translated from its headers,
/// whose bytes a driver reads as the C structure.
pub(crate) trait Param: Copy {}

impl Param for ffi::h264::PictureParameterBuffer {}
impl Param for ffi::h264::IqMatrixBuffer {}
impl Param for ffi::h264::SliceParameterBuffer {}
impl Param for ffi::hevc::PictureParameterBuffer {}
impl Param for ffi::hevc::IqMatrixBuffer {}
impl Param for ffi::hevc::SliceParameterBuffer {}
impl Param for ffi::vc1::PictureParameterBuffer {}
impl Param for ffi::vc1::SliceParameterBuffer {}
impl Param for ffi::vp9::PictureParameterBuffer {}
impl Param for ffi::vp9::SliceParameterBuffer {}

/// What a session is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Setup {
    /// The `VAProfile`.
    pub(crate) profile: i32,
    /// The `VA_RT_FORMAT_*` of its surfaces.
    pub(crate) rt_format: u32,
    /// The image format pictures are read in: NV12 or P010.
    pub(crate) fourcc: u32,
    /// The pictures' decoded width and height.
    pub(crate) extent: [u32; 2],
    /// How many slots, each with a surface.
    pub(crate) slots: usize,
    /// How many surfaces beyond the slots', which slots move to while theirs is lent.
    pub(crate) spare: usize,
    /// Whether every picture is a progressive frame.
    pub(crate) progressive: bool,
}

/// A decoding session. Dropping it destroys what it made, in reverse, then lets go of its
/// surfaces and its display.
pub(crate) struct Session {
    setup: Setup,
    config: Id,
    context: Id,
    limits: Limits,
    reader: Reader,
    /// The surfaces, and the ID of each slot's. One still lent when the session is dropped is
    /// destroyed by whoever holds it.
    slots: Slots<Surface>,
    ids: Vec<Id>,
    display: Arc<Display>,
}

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

fn va(call: &'static str, status: ffi::Status) -> Result<(), DecodeError> {
    match status {
        ffi::STATUS_SUCCESS => Ok(()),
        status => Err(DecodeError::Va(call, status)),
    }
}

impl Setup {
    /// The size surfaces are made at: the pictures', in whole blocks of 16 samples where they are
    /// lent, as an encoder reads whole macroblocks.
    fn surface_extent(&self) -> [u32; 2] {
        match self.spare {
            0 => self.extent,
            _ => self.extent.map(|v| v.next_multiple_of(16)),
        }
    }
}

impl Session {
    /// Opens a session for `setup` on `display`, within `limits`.
    pub(crate) fn open(
        display: Display,
        setup: Setup,
        limits: &Limits,
    ) -> Result<Self, DecodeError> {
        let display = Arc::new(display);
        let extent = setup.surface_extent();
        let mut session = Self {
            setup,
            config: INVALID_ID,
            context: INVALID_ID,
            limits: *limits,
            reader: Reader::new(&display, setup.fourcc, extent, limits),
            slots: Slots::new(Vec::new(), 0),
            ids: Vec::new(),
            display,
        };
        session.create_config()?;
        session.create_surfaces()?;
        session.create_context()?;
        Ok(session)
    }

    /// The limits the session was opened within.
    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The surfaces, one per slot.
    pub(crate) fn surfaces(&self) -> &[Id] {
        &self.ids
    }

    fn create_config(&mut self) -> Result<(), DecodeError> {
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
                self.setup.profile,
                entrypoint::VLD,
                attribs.as_mut_ptr(),
                1,
                &mut self.config,
            )
        })
    }

    fn create_surfaces(&mut self) -> Result<(), DecodeError> {
        let s = &self.setup;
        let total = s.slots + s.spare;
        let formats = (s.rt_format, s.fourcc);
        let made = Surface::make(&self.display, formats, s.surface_extent(), total)
            .map_err(|status| DecodeError::Va("vaCreateSurfaces", status))?;
        if made.len() != total {
            return Err(DecodeError::Driver("fewer surfaces than asked for"));
        }
        self.slots = Slots::new(made, s.slots);
        self.ids = self.slots.all().take(s.slots).map(|s| s.id()).collect();
        Ok(())
    }

    fn create_context(&mut self) -> Result<(), DecodeError> {
        let [width, height] = self.setup.extent.map(|v| c_int::try_from(v).unwrap_or(0));
        let mut surfaces: Vec<Id> = self.slots.all().map(|s| s.id()).collect();
        let count = c_int::try_from(surfaces.len()).unwrap_or(0);
        let flag = if self.setup.progressive {
            ffi::PROGRESSIVE
        } else {
            0
        };
        let d = &self.display;
        // SAFETY: an initialised display and a config it made; the surfaces are its own, `count`
        // of them, read as hints; the ID is written to a live field.
        va("vaCreateContext", unsafe {
            (d.f.create_context)(
                d.handle,
                self.config,
                width,
                height,
                flag,
                surfaces.as_mut_ptr(),
                count,
                &mut self.context,
            )
        })
    }

    /// Creates a buffer of `kind` holding `items`.
    fn buffer<T: Param>(
        &self,
        kind: i32,
        items: &[T],
        made: &mut Buffers<'_>,
    ) -> Result<(), DecodeError> {
        let size = u32::try_from(size_of::<T>())
            .map_err(|_| DecodeError::Internal("a buffer past 4 GiB"))?;
        let count =
            u32::try_from(items.len()).map_err(|_| DecodeError::Internal("a buffer past 4 GiB"))?;
        let mut id = INVALID_ID;
        let d = &self.display;
        // SAFETY: an initialised display and its context; `items` holds `count` structures of
        // `size` bytes each, plain data the driver copies and doesn't write; the ID is written
        // to a live local.
        va("vaCreateBuffer", unsafe {
            (d.f.create_buffer)(
                d.handle,
                self.context,
                kind,
                size,
                count,
                items.as_ptr().cast::<c_void>().cast_mut(),
                &mut id,
            )
        })?;
        made.ids.push(id);
        Ok(())
    }

    /// Creates a buffer of `kind` holding the bytes `data`: slice data, or VC-1's bitplanes.
    fn data_buffer(
        &self,
        kind: i32,
        data: &[u8],
        made: &mut Buffers<'_>,
    ) -> Result<(), DecodeError> {
        let size = u32::try_from(data.len())
            .map_err(|_| DecodeError::Internal("slice data past 4 GiB"))?;
        let mut id = INVALID_ID;
        let d = &self.display;
        // SAFETY: as in `buffer`: `data` holds `size` bytes the driver copies.
        va("vaCreateBuffer", unsafe {
            (d.f.create_buffer)(
                d.handle,
                self.context,
                kind,
                size,
                1,
                data.as_ptr().cast::<c_void>().cast_mut(),
                &mut id,
            )
        })?;
        made.ids.push(id);
        Ok(())
    }

    /// Decodes a picture into the surface of `slot` from its picture parameters, scaling lists
    /// (if any), slice parameters and slice data.
    pub(crate) fn decode<P: Param, Q: Param, S: Param>(
        &mut self,
        slot: usize,
        picture: &P,
        iq: Option<&Q>,
        slices: &[S],
        data: &[u8],
    ) -> Result<(), DecodeError> {
        let mut made = Buffers {
            display: &self.display,
            ids: Vec::with_capacity(4),
        };
        self.buffer(
            buffer::PICTURE_PARAMETER,
            std::slice::from_ref(picture),
            &mut made,
        )?;
        if let Some(iq) = iq {
            self.buffer(buffer::IQ_MATRIX, std::slice::from_ref(iq), &mut made)?;
        }
        self.buffer(buffer::SLICE_PARAMETER, slices, &mut made)?;
        self.data_buffer(buffer::SLICE_DATA, data, &mut made)?;
        self.render(slot, &mut made)
    }

    /// Decodes a VC-1 picture into the surface of `slot` from its buffers and its data.
    pub(crate) fn decode_vc1(
        &mut self,
        slot: usize,
        b: &crate::vc1::Buffers,
        data: &[u8],
    ) -> Result<(), DecodeError> {
        let mut made = Buffers {
            display: &self.display,
            ids: Vec::with_capacity(4),
        };
        self.buffer(
            buffer::PICTURE_PARAMETER,
            std::slice::from_ref(&b.picture),
            &mut made,
        )?;
        if let Some(planes) = &b.bitplanes {
            self.data_buffer(buffer::BIT_PLANE, planes, &mut made)?;
        }
        self.buffer(buffer::SLICE_PARAMETER, &b.slices, &mut made)?;
        self.data_buffer(buffer::SLICE_DATA, data, &mut made)?;
        self.render(slot, &mut made)
    }

    /// Decodes a VP9 frame into the surface of `slot` from its buffers and its bytes.
    pub(crate) fn decode_vp9(
        &mut self,
        slot: usize,
        b: &crate::vp9::Buffers,
        data: &[u8],
    ) -> Result<(), DecodeError> {
        let mut made = Buffers {
            display: &self.display,
            ids: Vec::with_capacity(3),
        };
        self.buffer(
            buffer::PICTURE_PARAMETER,
            std::slice::from_ref(&b.picture),
            &mut made,
        )?;
        self.buffer(
            buffer::SLICE_PARAMETER,
            std::slice::from_ref(&b.slice),
            &mut made,
        )?;
        self.data_buffer(buffer::SLICE_DATA, data, &mut made)?;
        self.render(slot, &mut made)
    }

    /// Decodes into the surface of `slot` from the buffers `made`.
    fn render(&self, slot: usize, made: &mut Buffers<'_>) -> Result<(), DecodeError> {
        let target = *self
            .ids
            .get(slot)
            .ok_or(DecodeError::Internal("a slot past the surfaces"))?;
        let count = c_int::try_from(made.ids.len()).unwrap_or(0);
        let d = &self.display;
        // SAFETY: an initialised display, its context and one of the context's surfaces.
        va("vaBeginPicture", unsafe {
            (d.f.begin_picture)(d.handle, self.context, target)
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

impl Drop for Session {
    fn drop(&mut self) {
        // Waiting on each surface first lets the driver finish; one lent is waited for as well.
        for surface in self.slots.all() {
            let _ = surface.wait();
        }
        let d = &self.display;
        // SAFETY: each object was made on this display, is destroyed once, the context before its
        // config and before the surfaces (dropped after this), and only if it was made.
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

mod read;
