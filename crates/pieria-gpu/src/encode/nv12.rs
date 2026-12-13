//! NV12 pictures: a luma plane, then a chroma plane at half the width and height with Cb and Cr
//! interleaved, each row as wide as the picture.

/// Copies an NV12 `picture` of `size` into `out`, an NV12 picture of `coded` size (no smaller,
/// both even), repeating each row's last sample pair to the right and the last row downwards,
/// so the padding the encoder codes and the decoder crops costs few bits. Parts of `picture` or
/// `out` past what the sizes need are left alone; parts missing from a short `picture` stay as
/// they were in `out`.
pub fn pad_nv12(picture: &[u8], size: [u32; 2], coded: [u32; 2], out: &mut [u8]) {
    let [width, height] = size.map(|v| v as usize);
    let [coded_w, coded_h] = coded.map(|v| v as usize);
    if width == 0 || height == 0 || coded_w < width || coded_h < height {
        return;
    }
    let (luma, chroma) = picture.split_at(picture.len().min(width * height));
    let (out_luma, out_chroma) = out.split_at_mut(out.len().min(coded_w * coded_h));
    pad_plane(luma, [width, height], [coded_w, coded_h], 1, out_luma);
    pad_plane(
        chroma,
        [width, height / 2],
        [coded_w, coded_h / 2],
        2,
        out_chroma,
    );
}

/// As [`pad_nv12`], for P010: the same layout with each sample two bytes, little-endian.
pub fn pad_p010(picture: &[u8], size: [u32; 2], coded: [u32; 2], out: &mut [u8]) {
    let [width, height] = size.map(|v| v as usize);
    let [coded_w, coded_h] = coded.map(|v| v as usize);
    if width == 0 || height == 0 || coded_w < width || coded_h < height {
        return;
    }
    let (luma, chroma) = picture.split_at(picture.len().min(2 * width * height));
    let (out_luma, out_chroma) = out.split_at_mut(out.len().min(2 * coded_w * coded_h));
    pad_plane(
        luma,
        [2 * width, height],
        [2 * coded_w, coded_h],
        2,
        out_luma,
    );
    pad_plane(
        chroma,
        [2 * width, height / 2],
        [2 * coded_w, coded_h / 2],
        4,
        out_chroma,
    );
}

/// One plane of rows `size[0]` bytes wide, padded to `coded`, repeating the last `sample` bytes
/// of each row and the last row.
fn pad_plane(plane: &[u8], size: [usize; 2], coded: [usize; 2], sample: usize, out: &mut [u8]) {
    let [width, height] = size;
    let [coded_w, coded_h] = coded;
    let rows = out.chunks_exact_mut(coded_w).take(coded_h);
    for (out_row, source) in rows.zip(plane.chunks_exact(width).take(height)) {
        let (left, right) = out_row.split_at_mut(width);
        left.copy_from_slice(source);
        let edge = source.get(width.saturating_sub(sample)..).unwrap_or(&[]);
        for pad in right.chunks_mut(sample) {
            pad.iter_mut().zip(edge).for_each(|(to, from)| *to = *from);
        }
    }
    let last = height.saturating_sub(1) * coded_w;
    for row in height..coded_h {
        if (row + 1) * coded_w <= out.len() {
            out.copy_within(last..last + coded_w, row * coded_w);
        }
    }
}
