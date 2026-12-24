//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::picture::Picture;

/// A decoded frame, handed on in output order, as the GPU decoders hand theirs on.
#[derive(Debug)]
pub struct Frame<'a> {
    /// Its width and height: `UpscaledWidth` and `FrameHeight`.
    pub size: [u32; 2],
    /// The size the stream asks it to be shown at: `RenderWidth` and `RenderHeight`.
    pub render_size: [u32; 2],
    /// Bits per sample: 8 or 10.
    pub bit_depth: u8,
    /// Whether the stream has no chroma: the chroma samples of `data` are all mid-grey.
    pub monochrome: bool,
    /// Its samples. At 8 bits, NV12: the luma plane, then U and V interleaved at half size
    /// (rounded up, for odd sizes), with no padding. At 10 bits, P010: the same layout, each
    /// sample two bytes, little endian, in the top ten bits.
    pub data: &'a [u8],
    /// Its number among the frames shown, from 0.
    pub order: i32,
    /// The tag the caller gave the temporal unit that showed it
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
    /// Temporal units dropped whole as unreadable.
    pub dropped_units: u64,
    /// Frames passed over where decoding starts: those before the first key frame.
    pub skipped_pictures: u64,
    /// Tiles whose symbols ran past their data: each is concealed whole, from the frame
    /// decoded before where that has the same shape, in mid-grey otherwise.
    pub damaged_tiles: u64,
    /// Tiles whose symbols stayed within their data but whose data doesn't end with the
    /// padding the specification asks for: they are kept as decoded.
    pub untidy_tiles: u64,
    /// Superblocks concealed, in damaged tiles.
    pub concealed_blocks: u64,
    /// Frames shown or referred to that the stream never held: lost, or before the frame the
    /// stream started at. A grey picture stands for each.
    pub missing_references: u64,
}

/// Writes `picture` to `out`: as NV12 at 8 bits, as P010 above.
pub(crate) fn write(picture: &Picture, out: &mut Vec<u8>) {
    let (w, h) = (picture.width, picture.height);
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
    for y in 0..h {
        for &s in luma.row(0, y, w) {
            put(out, s);
        }
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let grey = 1u16 << (picture.bit_depth - 1);
    for y in 0..ch {
        if picture.monochrome {
            (0..2 * cw).for_each(|_| put(out, grey));
            continue;
        }
        for (&u, &v) in cb.row(0, y, cw).iter().zip(cr.row(0, y, cw)) {
            put(out, u);
            put(out, v);
        }
    }
}
