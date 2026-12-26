//! A decoding session on one display: its config, context and surfaces, the buffers each
//! picture is decoded from, and copying decoded pictures out.

use std::sync::Arc;

use pieria_core::Limits;

pub(crate) use super::context::Plain as Param;
use super::context::{Buffers, Config, Context, Failed, Uses};
use super::surface::finish;
use super::{Display, Reader, Surface};
use crate::error::DecodeError;
use crate::ffi::{self, ConfigAttrib, Id, attrib, buffer, entrypoint};
use crate::slots::Slots;

impl Param for ffi::h264::PictureParameterBuffer {}
impl Param for ffi::h264::IqMatrixBuffer {}
impl Param for ffi::h264::SliceParameterBuffer {}
impl Param for ffi::hevc::PictureParameterBuffer {}
impl Param for ffi::hevc::IqMatrixBuffer {}
impl Param for ffi::hevc::SliceParameterBuffer {}
impl Param for ffi::mpeg2::PictureParameterBuffer {}
impl Param for ffi::mpeg2::IqMatrixBuffer {}
impl Param for ffi::mpeg2::SliceParameterBuffer {}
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

/// A decoding session. Dropping it waits for its jobs, then lets go of its context, its surfaces
/// and its display; each is destroyed by its last holder, a surface after its context.
pub(crate) struct Session {
    context: Arc<Context>,
    limits: Limits,
    reader: Reader,
    /// The surfaces, and the ID of each slot's.
    slots: Slots<Surface>,
    ids: Vec<Id>,
    display: Arc<Display>,
}

pub(super) fn failed((call, status): Failed) -> DecodeError {
    DecodeError::Va(call, status)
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
        let mut attribs = [ConfigAttrib {
            type_: attrib::RT_FORMAT,
            value: setup.rt_format,
        }];
        let does = (setup.profile, entrypoint::VLD);
        let config = Config::new(&display, does, &mut attribs).map_err(failed)?;
        let total = setup.slots + setup.spare;
        let formats = (setup.rt_format, setup.fourcc);
        let surfaces = Surface::make(&display, formats, extent, total)
            .map_err(|status| DecodeError::Va("vaCreateSurfaces", status))?;
        if surfaces.len() != total {
            return Err(DecodeError::Driver("fewer surfaces than asked for"));
        }
        let flag = if setup.progressive {
            ffi::PROGRESSIVE
        } else {
            0
        };
        let context = Context::new(config, setup.extent, flag, &surfaces).map_err(failed)?;
        Ok(Self {
            context,
            limits: *limits,
            reader: Reader::new(&display, setup.fourcc, extent, limits),
            ids: surfaces.iter().take(setup.slots).map(|s| s.id()).collect(),
            slots: Slots::new(surfaces, setup.slots),
            display,
        })
    }

    /// The limits the session was opened within.
    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The surfaces, one per slot.
    pub(crate) fn surfaces(&self) -> &[Id] {
        &self.ids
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
        let mut made = Buffers::new(&self.context);
        made.add(buffer::PICTURE_PARAMETER, std::slice::from_ref(picture))
            .map_err(failed)?;
        if let Some(iq) = iq {
            made.add(buffer::IQ_MATRIX, std::slice::from_ref(iq))
                .map_err(failed)?;
        }
        made.add(buffer::SLICE_PARAMETER, slices).map_err(failed)?;
        made.add_bytes(buffer::SLICE_DATA, data).map_err(failed)?;
        self.submit(slot, made)
    }

    /// Decodes a VC-1 picture into the surface of `slot` from its buffers and its data.
    pub(crate) fn decode_vc1(
        &mut self,
        slot: usize,
        b: &crate::vc1::Buffers,
        data: &[u8],
    ) -> Result<(), DecodeError> {
        let mut made = Buffers::new(&self.context);
        made.add(buffer::PICTURE_PARAMETER, std::slice::from_ref(&b.picture))
            .map_err(failed)?;
        if let Some(planes) = &b.bitplanes {
            made.add_bytes(buffer::BIT_PLANE, planes).map_err(failed)?;
        }
        made.add(buffer::SLICE_PARAMETER, &b.slices)
            .map_err(failed)?;
        made.add_bytes(buffer::SLICE_DATA, data).map_err(failed)?;
        self.submit(slot, made)
    }

    /// Decodes a VP9 frame into the surface of `slot` from its buffers and its bytes.
    pub(crate) fn decode_vp9(
        &mut self,
        slot: usize,
        b: &crate::vp9::Buffers,
        data: &[u8],
    ) -> Result<(), DecodeError> {
        let mut made = Buffers::new(&self.context);
        made.add(buffer::PICTURE_PARAMETER, std::slice::from_ref(&b.picture))
            .map_err(failed)?;
        made.add(buffer::SLICE_PARAMETER, std::slice::from_ref(&b.slice))
            .map_err(failed)?;
        made.add_bytes(buffer::SLICE_DATA, data).map_err(failed)?;
        self.submit(slot, made)
    }

    /// Decodes into the surface of `slot` from the buffers `made`.
    fn submit(&self, slot: usize, made: Buffers) -> Result<(), DecodeError> {
        let surface = self.surface(slot)?;
        made.submit(surface, Uses::default()).map_err(failed)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Those lent too, whoever holds them.
        finish(self.slots.all());
    }
}

mod read;
