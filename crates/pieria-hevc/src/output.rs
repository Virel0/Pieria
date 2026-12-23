//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::picture::Picture;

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

/// Writes the `crop` part of `picture` to `out`: as NV12 at 8 bits, as P010 above.
pub(crate) fn write(picture: &Picture, crop: Crop, out: &mut Vec<u8>) {
    let [left, top, w, h] = crop;
    let [luma, cb, cr] = &picture.planes;
    let wide = picture.bit_depth > 8;
    let up = 16u32.saturating_sub(picture.bit_depth);
    out.clear();
    let put = |out: &mut Vec<u8>, s: u16| {
        if wide {
            out.extend_from_slice(&(s << up).to_le_bytes());
        } else {
            out.push(s as u8);
        }
    };
    for y in top..top + h {
        for &s in luma.row(left, y, w) {
            put(out, s);
        }
    }
    let (cl, ct, cw, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    for y in ct..ct + ch {
        for (&u, &v) in cb.row(cl, y, cw).iter().zip(cr.row(cl, y, cw)) {
            put(out, u);
            put(out, v);
        }
    }
}
