//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::picture::View;
use crate::plane::{Lines, Sample};
use crate::simd::stream::{Rows, paired, plain};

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
    /// sample two bytes, little endian, in the top ten bits. Empty for a frame not wanted
    /// ([`Decoder::set_wanted`](crate::Decoder::set_wanted)).
    pub data: &'a [u8],
    /// Its number among the frames shown, from 0.
    pub order: i32,
    /// The tag the caller gave the temporal unit that showed it
    /// ([`Decoder::set_tag`](crate::Decoder::set_tag)), if any.
    pub tag: Option<u64>,
    /// Whether the stream asks for film grain that `data` doesn't have, as
    /// [`Decoder::set_film_grain`](crate::Decoder::set_film_grain) left it out.
    pub grain_left_out: bool,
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
    Writer::new(picture, out).rows(picture, 0);
}

/// Writes a picture as [`write`] does, some rows at a time.
pub(crate) struct Writer<'o> {
    luma: &'o mut [u8],
    chroma: &'o mut [u8],
}

impl<'o> Writer<'o> {
    /// What writes a picture of the size and kind of `picture` to `out`.
    pub(crate) fn new<T: Sample>(picture: &View<'_, T>, out: &'o mut Vec<u8>) -> Self {
        out.resize(picture.bytes(), 0);
        let luma = (picture.width * picture.height) << usize::from(picture.bit_depth > 8);
        let luma = luma.min(out.len());
        let (luma, chroma) = out.split_at_mut(luma);
        Self { luma, chroma }
    }

    /// Writes `rows`, a picture of the same width, as the rows from the even `top` on.
    pub(crate) fn rows<T: Sample>(&mut self, rows: &View<'_, T>, top: usize) {
        let (w, h, each) = (rows.width, rows.height, size_of::<T>());
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let [luma, cb, cr] = &rows.planes;
        // Whole planes of the picture's own kind of sample go out in rows of registers.
        let whole = luma.width >= w && cb.width >= cw && cr.width == cb.width;
        if whole && !rows.monochrome && (each > 1) == (rows.bit_depth > 8) {
            let up = 16u32.saturating_sub(rows.bit_depth) * u32::from(each > 1);
            let of = |plane: &Lines<'_, T>, width: usize, rows: usize| Rows {
                stride: plane.width,
                width,
                rows,
                up,
            };
            let to = self.luma.get_mut(top * w * each..).unwrap_or_default();
            plain(luma.data, of(luma, w, h), to);
            let to = self.chroma.get_mut(top / 2 * 2 * cw * each..);
            paired(cb.data, cr.data, of(cb, cw, ch), to.unwrap_or_default());
        } else if rows.bit_depth > 8 {
            let up = 16u32.saturating_sub(rows.bit_depth);
            self.rows_as(rows, top, |s| (s << up).to_le_bytes());
        } else {
            self.rows_as(rows, top, |s| [s as u8]);
        }
    }

    /// [`Writer::rows`] with `bytes` giving the `N` bytes of a sample.
    fn rows_as<T: Sample, const N: usize>(
        &mut self,
        rows: &View<'_, T>,
        top: usize,
        bytes: impl Fn(u16) -> [u8; N],
    ) {
        let (w, h) = (rows.width, rows.height);
        let cw = w.div_ceil(2);
        let [luma, cb, cr] = &rows.planes;
        let lines = self.luma.as_chunks_mut::<N>().0.chunks_exact_mut(w.max(1));
        for (y, out) in lines.skip(top).take(h).enumerate() {
            for (out, &s) in out.iter_mut().zip(luma.row(0, y, w)) {
                *out = bytes(s.into());
            }
        }
        let lines = self
            .chroma
            .as_chunks_mut::<N>()
            .0
            .chunks_exact_mut((2 * cw).max(1));
        for (y, out) in lines.skip(top / 2).take(h.div_ceil(2)).enumerate() {
            if rows.monochrome {
                out.fill(bytes(1 << (rows.bit_depth - 1)));
                continue;
            }
            let samples = cb.row(0, y, cw).iter().zip(cr.row(0, y, cw));
            for ([u_out, v_out], (&u, &v)) in out.as_chunks_mut().0.iter_mut().zip(samples) {
                (*u_out, *v_out) = (bytes(u.into()), bytes(v.into()));
            }
        }
    }
}
