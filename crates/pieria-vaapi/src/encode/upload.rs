//! Copying a picture into a surface's mapped image: NV12 or P010 (a luma plane, then Cb and Cr
//! interleaved at half size), each row of the image `pitch` bytes apart, the picture padded out
//! to the coded size by repeating its last column and row, so the padding the encoder codes and
//! the decoder crops costs few bits.

use super::error::EncodeError;

/// Where a mapped image's planes are: their offsets and row pitches in bytes, as the driver
/// described them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) offsets: [u32; 2],
    pub(crate) pitches: [u32; 2],
}

/// Copies `picture`, `size` samples of `sample` bytes each, into `image` laid out as `layout`,
/// padded to `coded`. The driver's layout is checked: every row it says the image holds must
/// lie inside it.
pub(crate) fn copy_padded(
    picture: &[u8],
    [size, coded]: [[u32; 2]; 2],
    sample: usize,
    image: &mut [u8],
    layout: &Layout,
) -> Result<(), EncodeError> {
    let [width, height] = size.map(|v| v as usize);
    let [coded_w, coded_h] = coded.map(|v| v as usize);
    let luma = width * height * sample;
    let (luma_plane, chroma_plane) = picture
        .split_at_checked(luma)
        .ok_or(EncodeError::Invalid("a picture shorter than its size"))?;
    let planes = [
        (luma_plane, [width, height], [coded_w, coded_h], sample),
        (
            chroma_plane,
            [width, height / 2],
            [coded_w, coded_h / 2],
            2 * sample,
        ),
    ];
    for (index, (plane, [w, h], [cw, ch], pixel)) in planes.into_iter().enumerate() {
        let offset = layout.offsets.get(index).copied().unwrap_or(0) as usize;
        let pitch = layout.pitches.get(index).copied().unwrap_or(0) as usize;
        // Chroma rows hold `w / 2` pairs of `2 * sample` bytes: as many bytes as luma rows.
        let (row, coded_row) = (w * sample, cw * sample);
        let end = offset + pitch * ch.saturating_sub(1) + coded_row;
        if pitch < coded_row || end > image.len() {
            return Err(EncodeError::Driver("an image smaller than its picture"));
        }
        let target = image.get_mut(offset..end).unwrap_or_default();
        copy_plane(plane, [row, h], [coded_row, ch], pitch, pixel, target);
    }
    Ok(())
}

/// Copies `picture`, a P010 one of `size`, into `image` laid out as `layout` as NV12: each sample to
/// the nearest of 8 bits. The driver's layout is checked as [`copy_padded`] does.
pub(crate) fn copy_narrowed(
    picture: &[u8],
    size: [u32; 2],
    image: &mut [u8],
    layout: &Layout,
) -> Result<(), EncodeError> {
    let [width, height] = size.map(|v| v as usize);
    let (luma, chroma) = picture
        .split_at_checked(2 * width * height)
        .ok_or(EncodeError::Invalid("a picture shorter than its size"))?;
    let planes = [(luma, height), (chroma, height / 2)];
    for (index, (plane, rows)) in planes.into_iter().enumerate() {
        let offset = layout.offsets.get(index).copied().unwrap_or(0) as usize;
        let pitch = layout.pitches.get(index).copied().unwrap_or(0) as usize;
        let end = offset + pitch * rows.saturating_sub(1) + width;
        if width == 0 || pitch < width || end > image.len() {
            return Err(EncodeError::Driver("an image smaller than its picture"));
        }
        let target = image.get_mut(offset..end).unwrap_or_default();
        for (row, out) in plane.chunks_exact(2 * width).zip(target.chunks_mut(pitch)) {
            for (to, from) in out.iter_mut().zip(row.as_chunks::<2>().0) {
                *to = (u16::from_le_bytes(*from).saturating_add(1 << 7) >> 8) as u8;
            }
        }
    }
    Ok(())
}

/// Copies `h` rows of `row` bytes from `plane` into rows of `target` `pitch` apart, each padded
/// to `coded_row` bytes with its last `pixel` bytes, then repeats the last row to `coded_h`
/// rows. Rows missing from a short `plane` are left as they were.
fn copy_plane(
    plane: &[u8],
    [row, h]: [usize; 2],
    [coded_row, coded_h]: [usize; 2],
    pitch: usize,
    pixel: usize,
    target: &mut [u8],
) {
    if row == 0 || h == 0 {
        return;
    }
    for (index, source) in plane.chunks_exact(row).take(h).enumerate() {
        let Some(out) = target.get_mut(index * pitch..index * pitch + coded_row) else {
            return;
        };
        let (left, right) = out.split_at_mut(row);
        left.copy_from_slice(source);
        let edge = source.get(row.saturating_sub(pixel)..).unwrap_or_default();
        for pad in right.chunks_mut(pixel) {
            pad.iter_mut().zip(edge).for_each(|(to, from)| *to = *from);
        }
    }
    let last = (h - 1) * pitch;
    for index in h..coded_h {
        if index * pitch + coded_row <= target.len() {
            target.copy_within(last..last + coded_row, index * pitch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_an_nv12_picture_into_pitched_planes() {
        // 4x2 luma, 4x1 chroma (two Cb/Cr pairs), coded as 6x4 in rows of 8 bytes.
        let picture = [1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 11, 21];
        let mut image = [0u8; 8 * 4 + 8 * 2];
        let layout = Layout {
            offsets: [0, 32],
            pitches: [8, 8],
        };
        copy_padded(&picture, [[4, 2], [6, 4]], 1, &mut image, &layout).unwrap();
        assert_eq!(image[..8], [1, 2, 3, 4, 4, 4, 0, 0]);
        assert_eq!(image[8..16], [5, 6, 7, 8, 8, 8, 0, 0]);
        assert_eq!(image[16..24], [5, 6, 7, 8, 8, 8, 0, 0]);
        assert_eq!(image[24..32], [5, 6, 7, 8, 8, 8, 0, 0]);
        assert_eq!(image[32..40], [10, 20, 11, 21, 11, 21, 0, 0]);
        assert_eq!(image[40..48], [10, 20, 11, 21, 11, 21, 0, 0]);
    }

    #[test]
    fn narrows_p010_to_the_nearest_of_8_bits() {
        // 2x2 luma of 10 bits in the top of 16, one chroma pair, in rows of 4 bytes.
        let deep = [64, 65, 66, 1023, 512, 514].map(|v: u16| (v << 6).to_le_bytes());
        let layout = Layout {
            offsets: [0, 8],
            pitches: [4, 4],
        };
        let mut image = [7u8; 10];
        copy_narrowed(deep.as_flattened(), [2, 2], &mut image, &layout).unwrap();
        assert_eq!(image, [16, 16, 7, 7, 17, 255, 7, 7, 128, 129]);
        // Rows past the image, or closer together than they are long, are refused.
        let refused = |size, pitch: u32| {
            let layout = Layout {
                pitches: [pitch; 2],
                ..layout
            };
            copy_narrowed(&[0; 96], size, &mut [0; 10], &layout).is_err()
        };
        assert!(refused([2, 4], 4) && refused([2, 2], 1) && !refused([2, 2], 4));
        assert!(copy_narrowed(&[0; 4], [2, 2], &mut image, &layout).is_err());
    }

    #[test]
    fn pads_p010_by_whole_samples() {
        // 2x2 luma of 16-bit samples, one chroma pair, coded as 4x2.
        let picture = [1, 0, 2, 0, 3, 0, 4, 0, 9, 1, 8, 1];
        let mut image = [0u8; 8 * 2 + 8];
        let layout = Layout {
            offsets: [0, 16],
            pitches: [8, 8],
        };
        copy_padded(&picture, [[2, 2], [4, 2]], 2, &mut image, &layout).unwrap();
        assert_eq!(image[..8], [1, 0, 2, 0, 2, 0, 2, 0]);
        assert_eq!(image[16..], [9, 1, 8, 1, 9, 1, 8, 1]);
    }

    #[test]
    fn refuses_a_layout_past_the_image() {
        let picture = [0u8; 6];
        let mut image = [0u8; 9];
        let layout = Layout {
            offsets: [0, 8],
            pitches: [4, 4],
        };
        let refused = copy_padded(&picture, [[2, 2], [2, 2]], 1, &mut image, &layout);
        assert_eq!(
            refused,
            Err(EncodeError::Driver("an image smaller than its picture"))
        );
        let narrow = Layout {
            offsets: [0, 8],
            pitches: [1, 4],
        };
        assert!(copy_padded(&picture, [[2, 2], [2, 2]], 1, &mut [0u8; 64], &narrow).is_err());
    }
}
