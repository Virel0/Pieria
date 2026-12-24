//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::finished::Picture;
use crate::plane::{Part, Sample, lines};
use crate::simd;

/// A decoded picture, handed on in output order, as the GPU decoders hand theirs on.
#[derive(Debug)]
pub struct Frame<'a> {
    /// Its width and height, after cropping.
    pub size: [u32; 2],
    /// Bits per sample: 8 or 10.
    pub bit_depth: u8,
    /// Its samples. At 8 bits, NV12: the luma plane, then Cb and Cr interleaved at half size
    /// (rounded up, for odd sizes), with no padding. At 10 bits, P010: the same layout, each
    /// sample two bytes, little endian, in the top ten bits.
    pub data: &'a [u8],
    /// Its `PicOrderCntVal`.
    pub order: i32,
    /// The tag the caller gave the unit holding the picture's first slice segment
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
    /// Slice segments skipped: unreadable headers, naming parameter sets the stream hadn't
    /// sent, or coming with no picture to belong to.
    pub skipped_slices: u64,
    /// Slice segments whose data broke off: the coding tree blocks they didn't decode are
    /// concealed.
    pub damaged_slices: u64,
    /// Coding tree blocks concealed, as no slice segment decoded them.
    pub concealed_blocks: u64,
    /// Pictures H.265 leaves out where decoding starts: those before the first IRAP picture,
    /// and the RASL pictures of an IRAP picture that starts a sequence.
    pub skipped_pictures: u64,
    /// Pictures the decoded picture buffer refused: they aren't decoded or output.
    pub dropped_pictures: u64,
    /// Slice segments whose reference lists name pictures that aren't there: lost, or before
    /// the picture the stream started at. They predict from a grey picture instead.
    pub missing_references: u64,
}

/// Where a picture's output rectangle lies: left, top, width and height in luma samples.
pub(crate) type Crop = [usize; 4];

/// Writes the `crop` part of `picture`, which must be finished, to `out`: as NV12 at 8 bits, as P010 above.
pub(crate) fn write(picture: &Picture, crop: Crop, out: &mut Vec<u8>) {
    let [left, top, w, h] = crop;
    let [luma, cb, cr] = [0, 1, 2].map(|c| picture.view(c));
    let (cl, ct, cw, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    let each = if picture.bit_depth > 8 { 2 } else { 1 };
    out.resize((w * h + 2 * cw * ch) * each, 0);
    let (y_out, uv_out) = out.split_at_mut(w * h * each);
    let (y_out, uv_out) = (
        y_out.chunks_exact_mut((w * each).max(1)),
        uv_out.chunks_exact_mut((2 * cw * each).max(1)),
    );
    let (at, cat) = (luma.at(left, top), cb.at(cl, ct));
    match (luma.samples, cb.samples, cr.samples) {
        (Part::Bytes(y), Part::Bytes(u), Part::Bytes(v)) => {
            for (to, from) in y_out.zip(lines(y, at, luma.width, w)) {
                simd::copy(from, to);
            }
            let chroma = lines(u, cat, cb.width, cw).zip(lines(v, cat, cr.width, cw));
            for (to, (u, v)) in uv_out.zip(chroma) {
                simd::pairs(u, v, 0, to);
            }
        }
        (Part::Words(y), Part::Words(u), Part::Words(v)) => {
            let up = 16u32.saturating_sub(picture.bit_depth);
            for (to, from) in y_out.zip(lines(y, at, luma.width, w)) {
                simd::raised(from, up, to);
            }
            let chroma = lines(u, cat, cb.width, cw).zip(lines(v, cat, cr.width, cw));
            for (to, (u, v)) in uv_out.zip(chroma) {
                simd::pairs(u, v, up, to);
            }
        }
        _ => {}
    }
}

/// Writes the numbers `from` shifted up by `up`, little endian. The twin of [`simd::raised`].
pub(crate) fn raised(from: &[u16], up: u32, to: &mut [u8]) {
    for (to, &s) in to.as_chunks_mut().0.iter_mut().zip(from) {
        *to = (s << up).to_le_bytes();
    }
}

/// Writes the samples `u` and `v` in turns: bytes as they are, 16-bit numbers shifted up by `up`
/// and little endian. The twin of [`simd::pairs`].
pub(crate) fn pairs<S: Sample>(u: &[S], v: &[S], up: u32, to: &mut [u8]) {
    let both = u.iter().zip(v);
    if size_of::<S>() == 1 {
        for (to, (u, v)) in to.as_chunks_mut().0.iter_mut().zip(both) {
            *to = (u.short() as u16 | (v.short() as u16) << 8).to_le_bytes();
        }
    } else {
        for (to, (u, v)) in to.as_chunks_mut().0.iter_mut().zip(both) {
            let [u, v] = [u, v].map(|s| u32::from((s.short() as u16) << up));
            *to = (u | v << 16).to_le_bytes();
        }
    }
}
