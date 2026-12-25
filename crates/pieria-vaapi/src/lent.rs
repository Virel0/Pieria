//! A decoded picture lent on the GPU: the decoder's surface itself, for an encoder on the same
//! device to read without the picture crossing to host memory and back.

use std::fmt;
use std::sync::Arc;

use pieria_core::Limits;

use crate::error::DecodeError;
use crate::readback::Crop;
use crate::sys::{Display, Reader, Surface};

/// A decoded picture still in the decoder's surface. The decoder writes nothing there until the
/// picture is dropped, though it may go on reading it as a reference. It may be passed to
/// another thread, and outlive its decoder.
pub struct Picture {
    surface: Arc<Surface>,
    crop: Crop,
    /// How much of the surface, from its top left, holds what was decoded or processed; the rest
    /// holds whatever was in the memory.
    written: [u32; 2],
    /// Where the picture was processed, the decoder's surface it is made from, held until it was
    /// waited for: the GPU may read it until then.
    source: Option<Arc<Surface>>,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("size", &self.crop.size)
            .field("bit_depth", &self.bit_depth())
            .finish_non_exhaustive()
    }
}

impl Picture {
    pub(crate) fn new(surface: Arc<Surface>, crop: Crop, written: [u32; 2]) -> Self {
        Self {
            surface,
            crop,
            written,
            source: None,
        }
    }

    /// The picture processed into `surface`, whose top left `crop` names and of which `written`
    /// was written, from `source`; none where it was waited for.
    pub(crate) fn processed(
        surface: Arc<Surface>,
        crop: Crop,
        written: [u32; 2],
        source: Option<Arc<Surface>>,
    ) -> Self {
        let mut picture = Self::new(surface, crop, written);
        picture.source = source;
        picture
    }

    /// Its width and height, after cropping.
    pub fn size(&self) -> [u32; 2] {
        self.crop.size
    }

    /// Bits per sample: 8 (NV12) or 10 (P010).
    pub fn bit_depth(&self) -> u8 {
        if self.crop.bytes == 2 { 10 } else { 8 }
    }

    /// Waits for the picture and copies it to `out`, as the decoder hands pictures on in host
    /// memory: for an encoder that can't read the surface.
    pub fn read(&mut self, limits: &Limits, out: &mut Vec<u8>) -> Result<(), DecodeError> {
        self.wait()?;
        let s = &self.surface;
        let mut reader = Reader::new(s.display(), s.fourcc(), s.extent(), limits);
        reader.read(s.id(), &self.crop, out)
    }

    /// Waits for the picture to be decoded, and for whatever reads it.
    pub(crate) fn wait(&mut self) -> Result<(), DecodeError> {
        let waited = self.surface.wait();
        self.source = None;
        waited.map_err(|status| DecodeError::Va("vaSyncSurface", status))
    }

    /// Whether an encoder that reads its surface to `coded` samples reads some never written.
    pub(crate) fn falls_short(&self, coded: [u32; 2]) -> bool {
        self.written
            .iter()
            .zip(coded)
            .any(|(&has, needs)| has < needs)
    }

    /// How much of its surface, from the top left, was written.
    pub(crate) fn written(&self) -> [u32; 2] {
        self.written
    }

    pub(crate) fn surface(&self) -> &Surface {
        &self.surface
    }

    pub(crate) fn display(&self) -> &Arc<Display> {
        self.surface.display()
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // The decoder may write what the picture is made from only once that is done.
        if self.source.is_some() {
            let _ = self.wait();
        }
    }
}

#[cfg(test)]
mod gpu_tests;
