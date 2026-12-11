//! What an NVDEC decoder is opened for, from a stream's first frame, and the checks every frame
//! goes through against it before it reaches the driver. Nothing here calls the driver, so the
//! decoder, its tests and fuzzing run the same checks.

use pieria_core::Limits;
use pieria_gpu::decode::av1::{Job, SLOTS};
use pieria_gpu::decode::{DecodeError, Format};

use super::av1::{self, Picture};
use crate::Error;

/// What a device decodes, as `cuvidGetDecoderCaps` answers for a codec and bit depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceSizes {
    /// The smallest coded width and height.
    pub smallest: [u32; 2],
    /// The largest coded width and height.
    pub largest: [u32; 2],
    /// The most macroblocks (16x16 samples) a coded picture may have.
    pub macroblocks: u32,
}

/// What a decoder is opened for: the first frame's format and size, its surfaces' size, and the
/// device's smallest frame. Frames of odd widths or heights are refused: NVIDIA's driver decoded
/// them otherwise than libdav1d, given the odd size or the even one (docs/observations/
/// nvdec-av1-decode.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Av1Layout {
    format: Format,
    size: [u32; 2],
    surface: [u32; 2],
    smallest: [u32; 2],
}

impl Av1Layout {
    /// The layout for a stream whose first frame is `first`, on a device of `device`; refuses
    /// a frame the device doesn't decode, by size or macroblocks, a frame of an odd size, and
    /// surfaces past `limits`.
    pub fn new(first: &Job, device: DeviceSizes, limits: &Limits) -> Result<Self, Error> {
        let size = first.setup.size;
        let surface = size.map(|s| s.next_multiple_of(2));
        let [w, h] = surface;
        let depth = first.format.bit_depth;
        let bytes = u64::from(w) * u64::from(h) * 3 / 2 * u64::from(depth.div_ceil(8));
        limits.allocation(bytes, 0)?;
        let macroblocks = u64::from(w.div_ceil(16)) * u64::from(h.div_ceil(16));
        let [fw, fh] = size;
        let ([min_w, min_h], [max_w, max_h]) = (device.smallest, device.largest);
        if w > max_w || h > max_h || macroblocks > u64::from(device.macroblocks) {
            return Err(unsupported(format!(
                "a {fw}x{fh} frame is larger than NVDEC here decodes, {max_w}x{max_h}"
            )));
        }
        if fw < min_w || fh < min_h {
            return Err(unsupported(format!(
                "a {fw}x{fh} frame is below NVDEC's smallest here, {min_w}x{min_h}"
            )));
        }
        if fw % 2 != 0 || fh % 2 != 0 {
            return Err(unsupported(format!(
                "a {fw}x{fh} frame (NVIDIA's driver decoded frames of odd sizes otherwise than \
                 AV1 does)"
            )));
        }
        Ok(Self {
            format: Format {
                coded_extent: size,
                ..first.format
            },
            size,
            surface,
            smallest: device.smallest,
        })
    }

    /// The format the decoder is opened for: the first frame's, its size as the coded size.
    pub fn format(&self) -> Format {
        self.format
    }

    /// The size of every frame: the first's.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// The surfaces' size.
    pub fn surface(&self) -> [u32; 2] {
        self.surface
    }

    /// Checks `job` against the decoder and lays it out as NVDEC takes it, without a GPU.
    pub fn check(&self, job: &Job) -> Result<(), Error> {
        self.picture(job, &[0; SLOTS as usize]).map(|_| ())
    }

    /// Refuses a frame of another profile, bit depth or size than the first (NVDEC puts a frame
    /// of another size out scaled to its surfaces), then lays it out as NVDEC takes it;
    /// `widths` holds the `FrameWidth` of the frame last decoded into each surface.
    pub(crate) fn picture(
        &self,
        job: &Job,
        widths: &[u32; SLOTS as usize],
    ) -> Result<Picture, Error> {
        let (f, first) = (&job.format, &self.format);
        if f.profile_idc != first.profile_idc || f.bit_depth != first.bit_depth {
            return Err(unsupported(format!(
                "AV1 profile {} at {} bits after profile {} at {} bits",
                f.profile_idc, f.bit_depth, first.profile_idc, first.bit_depth
            )));
        }
        if job.setup.size != self.size {
            let ([w, h], [fw, fh]) = (job.setup.size, self.size);
            return Err(unsupported(format!(
                "a {w}x{h} frame after {fw}x{fh} ones (NVDEC puts frames of another size out \
                 scaled)"
            )));
        }
        av1::picture(job, self.surface, self.smallest, widths)
    }
}

fn unsupported(why: String) -> Error {
    Error::Decode(DecodeError::Unsupported(why))
}

#[cfg(test)]
mod tests;
