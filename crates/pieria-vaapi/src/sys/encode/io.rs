//! Pictures into source surfaces, and bitstreams out of coded buffers.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::Arc;

use super::{EncodeSession, Surface, va};
use crate::encode::error::EncodeError;
use crate::error::DecodeError;
use crate::ffi::enc::{CODED_BUF_STATUS_BAD_BITSTREAM, CodedBufferSegment};
use crate::lent::Picture;
use crate::readback;
use crate::sys::writer::synced;

/// The most segments a coded buffer's list may hold before Pieria stops reading it: drivers
/// hand back one or a few.
const MOST_SEGMENTS: usize = 64;

impl EncodeSession {
    /// The surface `slot`'s picture is encoded from: the one lent, or its source surface.
    pub(super) fn input(&mut self, slot: usize) -> Result<Arc<Surface>, EncodeError> {
        match self.lent.get(slot) {
            Some(Some(picture)) => Ok(Arc::clone(picture.surface())),
            _ => self.source(slot),
        }
    }

    /// Takes a picture lent into `slot`: to be encoded from its own surface where that is on
    /// this display and holds the picture as the encoder reads it, and otherwise copied through
    /// host memory as [`EncodeSession::upload`] does. Waits for its decoding first, which says
    /// whether it failed.
    pub(crate) fn accept(&mut self, slot: usize, mut picture: Picture) -> Result<(), EncodeError> {
        if picture.size() != self.setup.size || picture.surface().fourcc() != self.setup.fourcc {
            return Err(EncodeError::Invalid("a picture of another size"));
        }
        if self.encodes(&picture) && self.padded(&mut picture)? {
            let entry = self
                .lent
                .get_mut(slot)
                .ok_or(EncodeError::Invalid("a slot past the encoder's"))?;
            *entry = Some(picture);
            return Ok(());
        }
        let mut copied = std::mem::take(&mut self.copied);
        picture
            .read(&self.limits, &mut copied)
            .map_err(lent_failure)?;
        // Let go of before the upload, as the decoder may need the surface.
        drop(picture);
        let uploaded = self.upload(slot, &copied);
        self.copied = copied;
        uploaded
    }

    /// Waits for `picture`, and pads it in its surface where the encoder reads past what was
    /// written there: not doing so costs the rows beside it several decibels. Whether it is ready;
    /// a driver that doesn't pad has every such picture copied.
    fn padded(&mut self, picture: &mut Picture) -> Result<bool, EncodeError> {
        picture.wait().map_err(lent_failure)?;
        if !picture.falls_short(self.setup.coded) {
            return Ok(true);
        }
        if !self.unpadded {
            let sizes = [picture.written(), self.setup.coded];
            let bytes = self.setup.sample_bytes;
            let padded = self.writer.derived(picture.surface().id(), |image, data| {
                readback::pad(image, data, sizes, bytes).map_err(lent_failure)
            });
            self.unpadded = padded.is_err();
        }
        Ok(!self.unpadded)
    }

    /// Whether `picture` can be encoded from the surface it's in: one of this display's, holding
    /// at least the size encoded.
    fn encodes(&self, picture: &Picture) -> bool {
        let surface = picture.surface();
        let [width, height] = surface.extent();
        let [coded_width, coded_height] = self.setup.coded;
        Arc::ptr_eq(picture.display(), &self.display)
            && width >= coded_width
            && height >= coded_height
    }

    /// Copies `picture` into `slot`'s source surface, padded to the coded size.
    pub(crate) fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), EncodeError> {
        let source = self.source(slot)?;
        self.writer.write(&source, picture)
    }

    /// Waits for `slot`'s picture, appends its bitstream to `out`, at most `max` bytes, and lets go
    /// of the picture.
    pub(crate) fn read(
        &mut self,
        slot: usize,
        out: &mut Vec<u8>,
        max: usize,
    ) -> Result<(), EncodeError> {
        let read = self.peek(slot, out, max);
        // Waited for, so the encoder reads the picture no more; where that failed, it's kept, and
        // waited for again as the session closes.
        if !matches!(read, Err(EncodeError::Va("vaSyncSurface", _)))
            && let Some(lent) = self.lent.get_mut(slot)
        {
            *lent = None;
        }
        read
    }

    /// As [`EncodeSession::read`], but keeps hold of the picture, to be encoded again.
    pub(crate) fn peek(
        &mut self,
        slot: usize,
        out: &mut Vec<u8>,
        max: usize,
    ) -> Result<(), EncodeError> {
        synced(&*self.input(slot)?)?;
        let coded = self.coded(slot);
        let d = &self.display;
        let mut mapped: *mut c_void = ptr::null_mut();
        // SAFETY: an initialised display and a coded buffer it made, whose picture was waited
        // for; the address of the segment list is written to a live local.
        va("vaMapBuffer", unsafe {
            (d.f.map_buffer)(d.handle, coded, &mut mapped)
        })?;
        let max = max.min(self.setup.coded_capacity as usize);
        // SAFETY: `mapped` is the coded buffer's segment list, mapped until the call below.
        let read = unsafe { read_segments(mapped, out, max) };
        // SAFETY: the buffer mapped above, unmapped once; nothing read from it is still used.
        let unmapped = va("vaUnmapBuffer", unsafe {
            (d.f.unmap_buffer)(d.handle, coded)
        });
        read.and(unmapped)
    }
}

/// Why a picture lent couldn't be taken.
fn lent_failure(e: DecodeError) -> EncodeError {
    match e {
        DecodeError::Va(call, status) => EncodeError::Va(call, status),
        DecodeError::Driver(what) => EncodeError::Driver(what),
        DecodeError::Limit(e) => EncodeError::Limit(e),
        _ => EncodeError::Invalid("a picture lent that can't be read"),
    }
}

/// Copies the bytes of the coded buffer segment list at `first` to `out`, at most `max` in
/// all, checking each segment the driver describes.
///
/// # Safety
///
/// `first` is null or the segment list of a coded buffer mapped for the whole call.
unsafe fn read_segments(
    first: *mut c_void,
    out: &mut Vec<u8>,
    max: usize,
) -> Result<(), EncodeError> {
    let mut at = first;
    let mut total = 0usize;
    for _ in 0..MOST_SEGMENTS {
        let Some(link) = NonNull::new(at.cast::<CodedBufferSegment>()) else {
            return Ok(());
        };
        // SAFETY: a mapped coded buffer is a list of `VACodedBufferSegment`s (va.h,
        // vaMapBuffer), each live and unchanged while the buffer is mapped; `link` is its first
        // element or a `next` link from one, and not null.
        let segment = unsafe { link.read() };
        if segment.status & CODED_BUF_STATUS_BAD_BITSTREAM != 0 {
            return Err(EncodeError::Output(
                "the driver says the picture is corrupt",
            ));
        }
        let size = segment.size as usize;
        total = total.saturating_add(size);
        if total > max {
            return Err(EncodeError::Output("a picture larger than its buffer"));
        }
        if size > 0 {
            if segment.buf.is_null() || segment.bit_offset != 0 {
                return Err(EncodeError::Driver("a coded segment Pieria can't read"));
            }
            // SAFETY: the segment's `size` bytes at `buf` lie in the mapped coded buffer, as the
            // driver describes them, and are only read while it stays mapped.
            let bytes = unsafe { std::slice::from_raw_parts(segment.buf.cast::<u8>(), size) };
            out.extend_from_slice(bytes);
        }
        at = segment.next;
    }
    if at.is_null() {
        Ok(())
    } else {
        Err(EncodeError::Driver("more coded segments than Pieria reads"))
    }
}
