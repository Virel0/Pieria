//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::store::View;

/// A decoded picture, handed on in output order, as the GPU decoders hand theirs on.
#[derive(Debug)]
pub struct Frame<'a> {
    /// Its width and height, after cropping.
    pub size: [u32; 2],
    /// Its samples as NV12: the luma plane, then Cb and Cr interleaved at half size (rounded
    /// up, for odd sizes), with no padding. Planar instead, the luma plane, then the Cb plane,
    /// then the Cr plane, where the decoder was asked for that
    /// ([`Decoder::set_planar`](crate::Decoder::set_planar)).
    pub data: &'a [u8],
    /// Its `PicOrderCnt()`.
    pub order: i32,
    /// The tag the caller gave the unit holding the picture's first slice
    /// ([`Decoder::set_tag`](crate::Decoder::set_tag)), if any.
    pub tag: Option<u64>,
}

/// What a stream held besides the pictures decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    /// Pictures decoded.
    pub pictures: u64,
    /// Frames handed on.
    pub frames: u64,
    /// Slices skipped: unreadable headers, or naming parameter sets the stream hadn't sent.
    pub skipped_slices: u64,
    /// Slices whose data broke off: the macroblocks they didn't decode are concealed.
    pub damaged_slices: u64,
    /// Macroblocks concealed, as no slice decoded them.
    pub concealed_macroblocks: u64,
    /// Pictures the decoded picture buffer refused: those it refused to begin aren't decoded,
    /// and none of them is output.
    pub dropped_pictures: u64,
    /// Slices whose reference lists name pictures that aren't there: lost, or before the
    /// picture the stream started at. They predict from another picture instead.
    pub missing_references: u64,
    /// Redundant slices (`redundant_pic_cnt` above 0), which are left out.
    pub redundant_slices: u64,
}

/// Where a picture's output rectangle lies: left, top, width and height in luma samples.
pub(crate) type Crop = [usize; 4];

/// Writes the `crop` part of `picture`, a frame which is finished, to `out` as three planes, Y,
/// Cb then Cr: each line copied as it is, with nothing to interleave.
pub(crate) fn planar(picture: View<'_>, crop: Crop, out: &mut Vec<u8>) {
    let [left, top, w, h] = crop;
    out.clear();
    for y in top..top + h {
        out.extend_from_slice(picture.luma(y).get(left..left + w).unwrap_or_default());
    }
    let (cl, ct, cwid, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    for comp in 0..2 {
        for y in ct..ct + ch {
            let line = picture.chroma(comp, y);
            out.extend_from_slice(line.get(cl..cl + cwid).unwrap_or_default());
        }
    }
}

/// Writes the `crop` part of `picture`, a frame which is finished, to `out` as NV12.
pub(crate) fn nv12(picture: View<'_>, crop: Crop, out: &mut Vec<u8>) {
    let [left, top, w, h] = crop;
    out.clear();
    for y in top..top + h {
        out.extend_from_slice(picture.luma(y).get(left..left + w).unwrap_or_default());
    }
    let (cl, ct, cwid, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    for y in ct..ct + ch {
        let cb = picture.chroma(0, y).get(cl..cl + cwid).unwrap_or_default();
        let cr = picture.chroma(1, y).get(cl..cl + cwid).unwrap_or_default();
        let at = out.len();
        out.resize(at + 2 * cb.len().min(cr.len()), 0);
        let row = out.get_mut(at..).unwrap_or_default();
        for (pair, (&u, &v)) in row.as_chunks_mut::<2>().0.iter_mut().zip(cb.iter().zip(cr)) {
            *pair = [u, v];
        }
    }
}
