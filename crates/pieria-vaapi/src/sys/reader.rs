//! Reading pictures out of surfaces into host memory, and copying one surface into another.

use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::Arc;

use pieria_core::Limits;

use super::Display;
use crate::error::DecodeError;
use crate::ffi::{self, INVALID_ID, Id, Image, ImageFormat};
use crate::readback::{self, Crop};

/// The most image formats a driver may list before Pieria refuses to make room for them.
const MOST_IMAGE_FORMATS: c_int = 256;

/// How pictures are read: from an image derived from the surface itself, or, where the driver
/// can't derive one, copied by the driver into an image of Pieria's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Readback {
    Untried,
    Derive,
    Copy,
}

fn va(call: &'static str, status: ffi::Status) -> Result<(), DecodeError> {
    match status {
        ffi::STATUS_SUCCESS => Ok(()),
        status => Err(DecodeError::Va(call, status)),
    }
}

/// Reads pictures out of the surfaces of one display that share a size and format.
pub(crate) struct Reader {
    /// The image format pictures are read in: NV12 or P010.
    fourcc: u32,
    /// The surfaces' width and height.
    extent: [u32; 2],
    limits: Limits,
    readback: Readback,
    /// Pieria's own image, for reading pictures where deriving fails and for copying between
    /// surfaces.
    image: Option<Image>,
    display: Arc<Display>,
}

impl Reader {
    /// A reader of `display`'s surfaces of `extent`, whose images are `fourcc`'s.
    pub(crate) fn new(
        display: &Arc<Display>,
        fourcc: u32,
        extent: [u32; 2],
        limits: &Limits,
    ) -> Self {
        Self {
            fourcc,
            extent,
            limits: *limits,
            readback: Readback::Untried,
            image: None,
            display: Arc::clone(display),
        }
    }

    /// Copies the part `crop` names of the picture in `surface`, one of the display's that was
    /// waited for, to `out`, as NV12 or P010 with no padding.
    pub(crate) fn read(
        &mut self,
        surface: Id,
        crop: &Crop,
        out: &mut Vec<u8>,
    ) -> Result<(), DecodeError> {
        if self.readback != Readback::Copy {
            match self.read_derived(surface, crop, out) {
                Ok(()) => {
                    self.readback = Readback::Derive;
                    return Ok(());
                }
                Err(e) if self.readback == Readback::Derive => return Err(e),
                Err(_) => self.readback = Readback::Copy,
            }
        }
        let image = self.own_image()?;
        let [width, height] = self.extent;
        let d = &self.display;
        // SAFETY: an initialised display, one of its surfaces, waited for, and an
        // image of the surfaces' size it made, which the driver writes the picture into.
        va("vaGetImage", unsafe {
            (d.f.get_image)(d.handle, surface, 0, 0, width, height, image.image_id)
        })?;
        self.copy_out(&image, crop, out)
    }

    /// Reads the picture through an image derived from `surface`, destroyed after.
    fn read_derived(&self, surface: Id, crop: &Crop, out: &mut Vec<u8>) -> Result<(), DecodeError> {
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
        let copied = if image.format.fourcc == self.fourcc {
            self.copy_out(&image, crop, out)
        } else {
            Err(DecodeError::Driver("a derived image in another format"))
        };
        // SAFETY: the image derived above, destroyed once, after its buffer was unmapped.
        let _ = unsafe { (d.f.destroy_image)(d.handle, image.image_id) };
        copied
    }

    /// Maps `image`'s buffer, copies the picture out of it and unmaps it.
    fn copy_out(&self, image: &Image, crop: &Crop, out: &mut Vec<u8>) -> Result<(), DecodeError> {
        let size = self
            .limits
            .allocation(u64::from(image.data_size), 0)
            .map_err(DecodeError::Limit)?;
        let d = &self.display;
        let mut mapped: *mut c_void = ptr::null_mut();
        // SAFETY: an initialised display and the buffer of an image it made; the address is
        // written to a live local.
        va("vaMapBuffer", unsafe {
            (d.f.map_buffer)(d.handle, image.buf, &mut mapped)
        })?;
        let copied = if mapped.is_null() {
            Err(DecodeError::Driver("a null mapping"))
        } else {
            // SAFETY: libva maps the image's whole buffer, `data_size` bytes, readable until it
            // is unmapped below; nothing writes it meanwhile, as its surface was waited for.
            let data = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), size) };
            readback::copy(image, data, crop, out)
        };
        // SAFETY: the buffer mapped above, unmapped once; `data` is out of use.
        let unmapped = va("vaUnmapBuffer", unsafe {
            (d.f.unmap_buffer)(d.handle, image.buf)
        });
        copied.and(unmapped)
    }

    /// Pieria's own image of the surfaces' size, made the first time it's needed.
    fn own_image(&mut self) -> Result<Image, DecodeError> {
        if let Some(image) = self.image {
            return Ok(image);
        }
        let mut format = self.image_format()?;
        let [width, height] = self.extent.map(|v| c_int::try_from(v).unwrap_or(0));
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
        self.image = Some(image);
        if image.format.fourcc != self.fourcc {
            return Err(DecodeError::Driver("an image in another format"));
        }
        Ok(image)
    }

    /// The driver's description of the reader's image format.
    fn image_format(&self) -> Result<ImageFormat, DecodeError> {
        let d = &self.display;
        // SAFETY: an initialised display; the call only answers a number.
        let capacity = unsafe { (d.f.max_num_image_formats)(d.handle) };
        if !(1..=MOST_IMAGE_FORMATS).contains(&capacity) {
            return Err(DecodeError::Driver("no image formats, or too many"));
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
            .find(|f| f.fourcc == self.fourcc)
            .ok_or(DecodeError::Driver(
                "no image format for the decoded pictures",
            ))
    }

    /// Copies the picture in the surface `source` into `target`, both the display's and waited
    /// for, through Pieria's image.
    pub(crate) fn copy(&mut self, source: Id, target: Id) -> Result<(), DecodeError> {
        let image = self.own_image()?;
        let [width, height] = self.extent;
        let d = &self.display;
        // SAFETY: an initialised display, its surface, waited for, and its own image of the
        // surfaces' size, which the driver writes.
        va("vaGetImage", unsafe {
            (d.f.get_image)(d.handle, source, 0, 0, width, height, image.image_id)
        })?;
        // SAFETY: as above, the driver now reading the image into the other surface, which no
        // decode is writing (it was waited for).
        va("vaPutImage", unsafe {
            (d.f.put_image)(
                d.handle,
                target,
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
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(image) = self.image {
            let d = &self.display;
            // SAFETY: an image this reader made on its display, destroyed once.
            let _ = unsafe { (d.f.destroy_image)(d.handle, image.image_id) };
        }
    }
}
