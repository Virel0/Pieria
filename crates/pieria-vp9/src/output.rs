//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::picture::{Picture, Sample};

/// A decoded frame, handed on in output order, as the GPU decoders hand theirs on.
#[derive(Debug)]
pub struct Frame<'a> {
    /// Its width and height: `FrameWidth` and `FrameHeight`.
    pub size: [u32; 2],
    /// Bits per sample: 8, 10 or 12.
    pub bit_depth: u8,
    /// Its samples. At 8 bits, NV12: the luma plane, then U and V interleaved at half size
    /// (rounded up, for odd sizes), with no padding. Above 8 bits the same layout, each sample
    /// two bytes, little endian, in the top bits (P010 at 10 bits).
    pub data: &'a [u8],
    /// Its number among the frames shown, from 0.
    pub order: i32,
    /// The tag the caller gave the chunk that showed it
    /// ([`Decoder::set_tag`](crate::Decoder::set_tag)), if any.
    pub tag: Option<u64>,
}

/// What a stream held besides the frames decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    /// Frames decoded.
    pub pictures: u64,
    /// Frames handed on.
    pub frames: u64,
    /// Frames dropped as unreadable, and those dropped after one up to the next key frame,
    /// which would have been predicted from them.
    pub dropped_frames: u64,
    /// Frames passed over where decoding starts: those before the first key frame.
    pub skipped_frames: u64,
    /// Tiles whose symbols ran past their data: the bits after it are read as zeros, as the
    /// specification's decoder reads them (9.2.2), and the frame is kept.
    pub overrun_tiles: u64,
}

/// Writes `picture` to `out` as NV12, or as its 16-bit kind above 8 bits.
pub(crate) fn write<T: Sample>(picture: &Picture<T>, out: &mut Vec<u8>) {
    out.clear();
    let wide = picture.bit_depth > 8;
    let up = 16 - picture.bit_depth;
    let put = |out: &mut Vec<u8>, s: T| {
        if wide {
            out.extend_from_slice(&((s.get() << up) as u16).to_le_bytes());
        } else {
            out.push(s.get() as u8);
        }
    };
    let [w, h] = picture.plane_size(0);
    for y in 0..h {
        for &s in picture.planes[0].row(0, y, w) {
            put(out, s);
        }
    }
    let [w, h] = picture.plane_size(1);
    for y in 0..h {
        let u = picture.planes[1].row(0, y, w);
        let v = picture.planes[2].row(0, y, w);
        for (&u, &v) in u.iter().zip(v) {
            put(out, u);
            put(out, v);
        }
    }
}
