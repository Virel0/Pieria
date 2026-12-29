//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::picture::{Done, Sample, Shared};
use crate::simd::stream::{Rows, paired, plain};

/// A decoded frame, handed on in output order, as the GPU decoders hand theirs on.
#[derive(Debug)]
pub struct Frame<'a> {
    /// Its width and height: `FrameWidth` and `FrameHeight`.
    pub size: [u32; 2],
    /// Bits per sample: 8, 10 or 12.
    pub bit_depth: u8,
    /// Its samples. At 8 bits, NV12: the luma plane, then U and V interleaved at half size
    /// (rounded up, for odd sizes), with no padding. Above 8 bits the same layout, each sample
    /// two bytes, little endian, in the top bits (P010 at 10 bits). Empty where
    /// [`Decoder::set_wanted`](crate::Decoder::set_wanted)'s closure passed the frame over.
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
    /// Of those, the frames dropped after a loss, before the next key frame.
    pub missing_references: u64,
    /// Frames passed over where decoding starts: those before the first key frame.
    pub skipped_frames: u64,
    /// Tiles whose symbols ran past their data: the bits after it are read as zeros, as the
    /// specification's decoder reads them (9.2.2), and the frame is kept.
    pub overrun_tiles: u64,
}

/// Waits for the whole of `picture` and writes it to `out`, if given: its size and bit depth.
pub(crate) fn hand_on<T: Sample>(
    picture: &Shared<T>,
    out: Option<&mut Vec<u8>>,
) -> ([usize; 2], u32) {
    if let Some(out) = out {
        picture.wait(usize::MAX, 1);
        write(picture, out);
    }
    (picture.size, picture.bit_depth)
}

/// Writes `picture` over `out` as NV12, or as its 16-bit kind above 8 bits.
pub(crate) fn write<T: Sample>(picture: &Shared<T>, out: &mut Vec<u8>) {
    let ([w, h], [cw, ch]) = (picture.plane_size(0), picture.plane_size(1));
    let each = size_of::<T>();
    out.resize((w * h + 2 * cw * ch) * each, 0);
    let luma_bytes = (w * h * each).min(out.len());
    let (to_luma, to_chroma) = out.split_at_mut(luma_bytes);
    let up = if each > 1 {
        16u32.saturating_sub(picture.bit_depth)
    } else {
        0
    };
    let of = |plane: &Done<T>, width: usize, rows: usize| Rows {
        stride: plane.stride,
        width,
        rows,
        up,
    };
    let [luma, u, v] = &picture.planes;
    plain(luma.rest(0, 0), of(luma, w, h), to_luma);
    if picture.luma_only {
        // Mid-grey: the top bit of each sample.
        let grey = if each > 1 { [0, 0x80] } else { [0x80; 2] };
        let samples = to_chroma.as_chunks_mut().0.iter_mut();
        samples.for_each(|sample| *sample = grey);
        return;
    }
    paired(u.rest(0, 0), v.rest(0, 0), of(u, cw, ch), to_chroma);
}
