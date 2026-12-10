//! Pictures into source surfaces, and bitstreams out of coded buffers.

use std::ffi::{c_int, c_void};
use std::ptr::{self, NonNull};

use super::{EncodeSession, va};
use crate::encode::error::EncodeError;
use crate::encode::upload::{Layout, copy_padded};
use crate::ffi::enc::{CODED_BUF_STATUS_BAD_BITSTREAM, CodedBufferSegment};
use crate::ffi::{INVALID_ID, Id, Image, ImageFormat};

/// The most segments a coded buffer's list may hold before Pieria stops reading it: drivers
/// hand back one or a few.
const MOST_SEGMENTS: usize = 64;
/// The most image formats a driver may list before Pieria refuses to make room for them.
const MOST_IMAGE_FORMATS: c_int = 256;
/// How much larger than the picture a mapped image may say it is: pitch and alignment padding.
const MOST_IMAGE_SLACK: u64 = 4;

/// How pictures go into source surfaces: through an image derived from the surface itself, or,
/// where the driver can't derive one, an image of Pieria's the driver copies from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::sys) enum Upload {
    Untried,
    Derive,
    Own(Image),
}

impl EncodeSession {
    fn sync(&self, surface: Id) -> Result<(), EncodeError> {
        let d = &self.display;
        // SAFETY: an initialised display and one of the session's surfaces.
        va("vaSyncSurface", unsafe {
            (d.f.sync_surface)(d.handle, surface)
        })
    }

    /// Copies `picture` into `slot`'s source surface, padded to the coded size.
    pub(crate) fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), EncodeError> {
        let surface = self.source(slot)?;
        self.sync(surface)?;
        if !matches!(self.upload, Upload::Own(_)) {
            match self.upload_derived(surface, picture) {
                Ok(()) => {
                    self.upload = Upload::Derive;
                    return Ok(());
                }
                Err(e) if self.upload == Upload::Derive => return Err(e),
                Err(_) => {}
            }
        }
        let image = self.own_image()?;
        self.fill(&image, picture)?;
        let [width, height] = self.setup.coded;
        let d = &self.display;
        // SAFETY: an initialised display, its own image of the surfaces' size, filled and
        // unmapped, and one of its surfaces, which no encode is reading (it was waited for).
        va("vaPutImage", unsafe {
            (d.f.put_image)(
                d.handle,
                surface,
                image.image_id,
                0,
                0,
                width,
                height,
                0,
                0,
                width,
                height,
            )
        })
    }

    /// Fills `surface` through an image derived from it, destroyed after.
    fn upload_derived(&self, surface: Id, picture: &[u8]) -> Result<(), EncodeError> {
        let mut image = Image {
            image_id: INVALID_ID,
            buf: INVALID_ID,
            ..Image::default()
        };
        let d = &self.display;
        // SAFETY: an initialised display and one of its surfaces, waited for; the description is
        // written to a live local.
        va("vaDeriveImage", unsafe {
            (d.f.derive_image)(d.handle, surface, &mut image)
        })?;
        let filled = if image.format.fourcc == self.setup.fourcc {
            self.fill(&image, picture)
        } else {
            Err(EncodeError::Driver("a derived image in another format"))
        };
        // SAFETY: the image derived above, destroyed once, after its buffer was unmapped.
        let _ = unsafe { (d.f.destroy_image)(d.handle, image.image_id) };
        filled
    }

    /// Maps `image`'s buffer, copies the picture in and unmaps it.
    fn fill(&self, image: &Image, picture: &[u8]) -> Result<(), EncodeError> {
        let [width, height] = self.setup.coded.map(u64::from);
        let most = width * height * 3 / 2 * u64::from(self.setup.sample_bytes) * MOST_IMAGE_SLACK;
        if u64::from(image.data_size) > most.max(1 << 20) || image.num_planes < 2 {
            return Err(EncodeError::Driver("an image of an unlikely size"));
        }
        let size = usize::try_from(image.data_size).unwrap_or(0);
        let d = &self.display;
        let mut mapped: *mut c_void = ptr::null_mut();
        // SAFETY: an initialised display and the buffer of an image it made; the address is
        // written to a live local.
        va("vaMapBuffer", unsafe {
            (d.f.map_buffer)(d.handle, image.buf, &mut mapped)
        })?;
        let filled = if mapped.is_null() {
            Err(EncodeError::Driver("a null mapping"))
        } else {
            // SAFETY: libva maps the image's whole buffer, `data_size` bytes, writable until it is
            // unmapped below; nothing else uses it meanwhile, as its surface was waited for.
            let data = unsafe { std::slice::from_raw_parts_mut(mapped.cast::<u8>(), size) };
            let [o0, o1, ..] = image.offsets;
            let [p0, p1, ..] = image.pitches;
            let layout = Layout {
                offsets: [o0, o1],
                pitches: [p0, p1],
            };
            let sizes = [self.setup.size, self.setup.coded];
            let sample = self.setup.sample_bytes as usize;
            copy_padded(picture, sizes, sample, data, &layout)
        };
        // SAFETY: the buffer mapped above, unmapped once; `data` is out of use.
        let unmapped = va("vaUnmapBuffer", unsafe {
            (d.f.unmap_buffer)(d.handle, image.buf)
        });
        filled.and(unmapped)
    }

    /// Pieria's own image of the surfaces' size, made the first time it's needed.
    fn own_image(&mut self) -> Result<Image, EncodeError> {
        if let Upload::Own(image) = self.upload {
            return Ok(image);
        }
        let mut format = self.image_format()?;
        let [width, height] = self.setup.coded.map(|v| c_int::try_from(v).unwrap_or(0));
        let mut image = Image {
            image_id: INVALID_ID,
            buf: INVALID_ID,
            ..Image::default()
        };
        let d = &self.display;
        // SAFETY: an initialised display; a format the driver listed, read; the description is
        // written to a live local.
        va("vaCreateImage", unsafe {
            (d.f.create_image)(d.handle, &mut format, width, height, &mut image)
        })?;
        self.upload = Upload::Own(image);
        if image.format.fourcc != self.setup.fourcc {
            return Err(EncodeError::Driver("an image in another format"));
        }
        Ok(image)
    }

    /// The driver's description of the pictures' image format.
    fn image_format(&self) -> Result<ImageFormat, EncodeError> {
        let d = &self.display;
        // SAFETY: an initialised display; the call only answers a number.
        let capacity = unsafe { (d.f.max_num_image_formats)(d.handle) };
        if !(1..=MOST_IMAGE_FORMATS).contains(&capacity) {
            return Err(EncodeError::Driver("no image formats, or too many"));
        }
        let mut formats = vec![ImageFormat::default(); usize::try_from(capacity).unwrap_or(0)];
        let mut count: c_int = 0;
        // SAFETY: `formats` has room for the `vaMaxNumImageFormats` entries libva says it may
        // write, and `count` is a live int.
        va("vaQueryImageFormats", unsafe {
            (d.f.query_image_formats)(d.handle, formats.as_mut_ptr(), &mut count)
        })?;
        let count = usize::try_from(count).unwrap_or(0).min(formats.len());
        formats
            .into_iter()
            .take(count)
            .find(|f| f.fourcc == self.setup.fourcc)
            .ok_or(EncodeError::Driver("no image format for the pictures"))
    }

    /// Waits for `slot`'s picture and appends its bitstream to `out`, at most `max` bytes.
    pub(crate) fn read(
        &mut self,
        slot: usize,
        out: &mut Vec<u8>,
        max: usize,
    ) -> Result<(), EncodeError> {
        let source = self.source(slot)?;
        let coded = self.coded(slot);
        self.sync(source)?;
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
