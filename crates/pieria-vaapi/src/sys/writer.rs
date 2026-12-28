//! Pictures from host memory into surfaces, for an encoder or for video processing.

use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::Arc;

use super::encode::va;
use super::{Display, Surface};
use crate::encode::error::EncodeError;
use crate::encode::upload::{Layout, copy_narrowed, copy_padded};
use crate::ffi::{INVALID_ID, Id, Image, ImageFormat};

/// The most image formats a driver may list before Pieria refuses to make room for them.
const MOST_IMAGE_FORMATS: c_int = 256;
/// How much larger than the picture a mapped image may say it is: pitch and alignment padding.
const MOST_IMAGE_SLACK: u64 = 4;

/// How pictures go into surfaces: through an image derived from the surface itself, or,
/// where the driver can't derive one, an image of Pieria's the driver copies from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Upload {
    Untried,
    Derive,
    Own(Image),
}

/// What pictures written into surfaces are, and what the surfaces take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Written {
    /// The surfaces' image format, NV12 or P010, and the pictures' unless they're narrowed.
    pub(crate) fourcc: u32,
    /// The pictures' size, and the size they're padded to in the surface.
    pub(crate) size: [u32; 2],
    pub(crate) coded: [u32; 2],
    /// Bytes per sample in the surface: 1 for NV12, 2 for P010.
    pub(crate) sample_bytes: u32,
    /// Whether the pictures are P010 and go into NV12 surfaces; they aren't padded then.
    pub(crate) narrowed: bool,
}

/// Writes pictures of one kind into surfaces of one display.
pub(crate) struct Writer {
    setup: Written,
    upload: Upload,
    display: Arc<Display>,
}

impl Writer {
    pub(crate) fn new(display: &Arc<Display>, setup: Written) -> Self {
        Self {
            setup,
            upload: Upload::Untried,
            display: Arc::clone(display),
        }
    }

    /// Copies `picture` into `source`, a surface of the display's, waited for first, padded to the
    /// coded size.
    pub(crate) fn write(&mut self, source: &Surface, picture: &[u8]) -> Result<(), EncodeError> {
        synced(source)?;
        let surface = source.id();
        if !matches!(self.upload, Upload::Own(_)) {
            match self.derived(surface, |image, data| self.copy_in(picture, image, data)) {
                Ok(()) => {
                    self.upload = Upload::Derive;
                    return Ok(());
                }
                Err(e) if self.upload == Upload::Derive => return Err(e),
                Err(_) => {}
            }
        }
        let image = self.own_image()?;
        self.mapped(&image, |image, data| self.copy_in(picture, image, data))?;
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

    /// Gives `change` the bytes of `surface`, waited for, through an image derived from it,
    /// destroyed after.
    pub(super) fn derived(
        &self,
        surface: Id,
        change: impl FnOnce(&Image, &mut [u8]) -> Result<(), EncodeError>,
    ) -> Result<(), EncodeError> {
        let mut image = Image {
            image_id: INVALID_ID,
            buf: INVALID_ID,
            ..Image::default()
        };
        let d = &self.display;
        // SAFETY: an initialised display and a surface on it, waited for; the description is
        // written to a live local.
        va("vaDeriveImage", unsafe {
            (d.f.derive_image)(d.handle, surface, &mut image)
        })?;
        let changed = if image.format.fourcc == self.setup.fourcc {
            self.mapped(&image, change)
        } else {
            Err(EncodeError::Driver("a derived image in another format"))
        };
        // SAFETY: the image derived above, destroyed once, after its buffer was unmapped.
        let _ = unsafe { (d.f.destroy_image)(d.handle, image.image_id) };
        changed
    }

    /// Copies `picture` into a mapped `image`, padded to the coded size.
    fn copy_in(&self, picture: &[u8], image: &Image, data: &mut [u8]) -> Result<(), EncodeError> {
        let [o0, o1, ..] = image.offsets;
        let [p0, p1, ..] = image.pitches;
        let layout = Layout {
            offsets: [o0, o1],
            pitches: [p0, p1],
        };
        if self.setup.narrowed {
            return copy_narrowed(picture, self.setup.size, data, &layout);
        }
        let sizes = [self.setup.size, self.setup.coded];
        let sample = self.setup.sample_bytes as usize;
        copy_padded(picture, sizes, sample, data, &layout)
    }

    /// Maps `image`'s buffer, gives it to `change` and unmaps it.
    fn mapped(
        &self,
        image: &Image,
        change: impl FnOnce(&Image, &mut [u8]) -> Result<(), EncodeError>,
    ) -> Result<(), EncodeError> {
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
        let changed = if mapped.is_null() {
            Err(EncodeError::Driver("a null mapping"))
        } else {
            // SAFETY: libva maps the image's whole buffer, `data_size` bytes, writable until it is
            // unmapped below; nothing else writes it meanwhile, as its surface was waited for.
            let data = unsafe { std::slice::from_raw_parts_mut(mapped.cast::<u8>(), size) };
            change(image, data)
        };
        // SAFETY: the buffer mapped above, unmapped once; `data` is out of use.
        let unmapped = va("vaUnmapBuffer", unsafe {
            (d.f.unmap_buffer)(d.handle, image.buf)
        });
        changed.and(unmapped)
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

    /// Lets go of Pieria's image, if there is one, unless the driver may be `copying` from it still:
    /// it is then left to the display's end.
    pub(crate) fn close(&mut self, copying: bool) {
        if let (false, Upload::Own(image)) = (copying, self.upload) {
            self.upload = Upload::Untried;
            let d = &self.display;
            // SAFETY: an image made on this display, destroyed once; every job on the surfaces it
            // was copied to is over.
            let _ = unsafe { (d.f.destroy_image)(d.handle, image.image_id) };
        }
    }
}

/// Waits for every job on `surface`.
pub(super) fn synced(surface: &Surface) -> Result<(), EncodeError> {
    (surface.wait()).map_err(|status| EncodeError::Va("vaSyncSurface", status))
}
