//! Copying a decoded picture out of an image a driver mapped: its luma plane, then its
//! interleaved chroma plane, cropped, as NV12 or P010 with no padding. Everything in the image's
//! description came from the driver, so every plane's rows are checked to lie inside the mapped
//! bytes before any is read.

use crate::error::DecodeError;
use crate::ffi::Image;

/// Where a picture lies in an image, and how wide its samples are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Crop {
    /// The top-left sample, x and y, both even.
    pub(crate) origin: [u32; 2],
    /// The width and height in samples.
    pub(crate) size: [u32; 2],
    /// Bytes per sample: 1 for NV12, 2 for P010.
    pub(crate) bytes: u32,
}

impl Crop {
    /// The bytes of the picture copied out: the luma plane and the chroma plane, whose rows
    /// and pairs are rounded up for odd sizes.
    pub(crate) fn len(&self) -> u64 {
        let [w, h] = self.size.map(u64::from);
        let (cw, ch) = (w.div_ceil(2) * 2, h.div_ceil(2));
        (w * h + cw * ch) * u64::from(self.bytes)
    }
}

/// Copies the picture `crop` names from `data`, the bytes of a mapped `image`, to `out`.
pub(crate) fn copy(
    image: &Image,
    data: &[u8],
    crop: &Crop,
    out: &mut Vec<u8>,
) -> Result<(), DecodeError> {
    let [x, y] = crop.origin;
    let [w, h] = crop.size;
    let fits = |end: u32, limit: u16| end <= u32::from(limit);
    if image.num_planes < 2
        || x % 2 != 0
        || y % 2 != 0
        || !fits(x.saturating_add(w), image.width)
        || !fits(y.saturating_add(h), image.height)
    {
        return Err(DecodeError::Driver(
            "an image that doesn't hold the picture",
        ));
    }
    out.clear();
    out.reserve(usize::try_from(crop.len()).unwrap_or(0));
    let bytes = usize::try_from(crop.bytes).unwrap_or(0);
    let plane = |p: usize, x: u32, y: u32, rows: u32, row_samples: u32, out: &mut Vec<u8>| {
        let pitch = image.pitches.get(p).copied().unwrap_or(0) as usize;
        let offset = image.offsets.get(p).copied().unwrap_or(0) as usize;
        let row = row_samples as usize * bytes;
        let left = x as usize * bytes;
        for r in 0..rows as usize {
            let start = offset
                .checked_add((y as usize + r).checked_mul(pitch)?)?
                .checked_add(left)?;
            out.extend_from_slice(data.get(start..start.checked_add(row)?)?);
        }
        Some(())
    };
    let chroma_rows = h.div_ceil(2);
    let chroma_samples = w.div_ceil(2) * 2;
    plane(0, x, y, h, w, out)
        .and_then(|()| plane(1, x, y / 2, chroma_rows, chroma_samples, out))
        .ok_or(DecodeError::Driver("an image whose planes pass its data"))
}

#[cfg(test)]
mod tests;
