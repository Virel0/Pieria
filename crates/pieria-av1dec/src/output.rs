//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::picture::View;
use crate::plane::Sample;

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

impl<T: Sample> View<'_, T> {
    /// How many bytes [`write`] makes of the picture.
    pub(crate) fn bytes(&self) -> usize {
        let (w, h) = (self.width, self.height);
        (w * h + 2 * w.div_ceil(2) * h.div_ceil(2)) << usize::from(self.bit_depth > 8)
    }
}

/// Writes `picture` to `out`: as NV12 at 8 bits, as P010 above.
pub(crate) fn write<T: Sample>(picture: &View<'_, T>, out: &mut Vec<u8>) {
    if picture.bit_depth > 8 {
        let up = 16u32.saturating_sub(picture.bit_depth);
        write_as(picture, out, |s| (s << up).to_le_bytes());
    } else {
        write_as(picture, out, |s| [s as u8]);
    }
}

/// [`write`] with `bytes` giving the `N` bytes of a sample.
fn write_as<T: Sample, const N: usize>(
    picture: &View<'_, T>,
    out: &mut Vec<u8>,
    bytes: impl Fn(u16) -> [u8; N],
) {
    let (w, h) = (picture.width, picture.height);
    let cw = w.div_ceil(2);
    let [luma, cb, cr] = &picture.planes;
    out.resize(picture.bytes(), 0);
    let (samples, _) = out.as_chunks_mut::<N>();
    let (y_out, uv_out) = samples.split_at_mut((w * h).min(samples.len()));
    for (y, out) in y_out.chunks_exact_mut(w.max(1)).enumerate() {
        for (out, &s) in out.iter_mut().zip(luma.row(0, y, w)) {
            *out = bytes(s.into());
        }
    }
    if picture.monochrome {
        uv_out.fill(bytes(1 << (picture.bit_depth - 1)));
        return;
    }
    for (y, out) in uv_out.chunks_exact_mut((2 * cw).max(1)).enumerate() {
        let samples = cb.row(0, y, cw).iter().zip(cr.row(0, y, cw));
        for ([u_out, v_out], (&u, &v)) in out.as_chunks_mut().0.iter_mut().zip(samples) {
            (*u_out, *v_out) = (bytes(u.into()), bytes(v.into()));
        }
    }
}
