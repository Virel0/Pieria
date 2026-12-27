//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use std::io::Write;

use crate::sample::{Kept, at_depth};
use crate::store::View;

/// A decoded picture, handed on in output order, as the GPU decoders hand theirs on.
#[derive(Debug)]
pub struct Frame<'a> {
    /// Its width and height, after cropping.
    pub size: [u32; 2],
    /// Bits per sample: 8, 9 or 10.
    pub bit_depth: u8,
    /// Its samples. At 8 bits, NV12: the luma plane, then Cb and Cr interleaved at half size
    /// (rounded up, for odd sizes), with no padding. Above, P010: the same layout, each sample
    /// two bytes, little endian, in their top bits (at 9 bits too).
    ///
    /// Planar instead, the luma plane, then the Cb plane, then the Cr plane, where the decoder
    /// was asked for that ([`Decoder::set_planar`](crate::Decoder::set_planar)): above 8 bits
    /// each sample is then two bytes, little endian, as the number it is, in their low bits.
    ///
    /// Empty where the decoder was asked to leave the samples where they are
    /// ([`Decoder::set_in_place`](crate::Decoder::set_in_place)), for [`Frame::write_planar`],
    /// [`Frame::row`] and [`Frame::pack`].
    pub data: &'a [u8],
    /// Its `PicOrderCnt()`.
    pub order: i32,
    /// The tag the caller gave the unit holding the picture's first slice
    /// ([`Decoder::set_tag`](crate::Decoder::set_tag)), if any.
    pub tag: Option<u64>,
    /// The picture itself, finished, and the part of it handed on.
    pub(crate) picture: (View<'a>, Crop),
}

/// The bytes [`Frame::write_planar`] gathers lines in before writing them: few enough to stay
/// in a processor's nearest caches, where a whole frame would go to memory and back.
const PIECE: usize = 1 << 16;

impl Frame<'_> {
    /// Writes the frame's samples to `out` as three planes, Y, Cb then Cr, as `data` holds them
    /// after [`Decoder::set_planar`](crate::Decoder::set_planar), read from the decoded picture
    /// a piece at a time rather than from a copy of all of it. Gives the writer's error.
    pub fn write_planar(&self, out: &mut dyn Write) -> std::io::Result<()> {
        let (view, crop) = self.picture;
        at_depth!(view.bits(), S => write_planes::<S>(view, crop, out))
    }

    /// Writes row `y` of luma, or of Cb and Cr in turns (`chroma`), to `out` as NV12 or P010 has
    /// it, read from the decoded picture; nothing where the frame has no such row.
    pub fn row(&self, chroma: bool, y: usize, out: &mut [u8]) {
        let (view, [left, top, w, h]) = self.picture;
        at_depth!(view.bits(), S => {
            let rows = if chroma { h.div_ceil(2) } else { h };
            if y >= rows {
                return;
            }
            if chroma {
                let (left, wide) = (left / 2, w.div_ceil(2));
                put_pairs::<S>(out, [0, 1].map(|comp| {
                    let line = view.chroma(comp, top / 2 + y);
                    line.get(left..left + wide).unwrap_or_default()
                }));
            } else {
                let line: &[S] = view.luma(top + y);
                put_line(out, 0, line.get(left..left + w).unwrap_or_default(), to_top::<S>());
            }
        });
    }

    /// Puts the whole frame in `out` as NV12 or P010, as `data` holds it where the decoder wasn't
    /// asked for another form.
    pub fn pack(&self, out: &mut Vec<u8>) {
        let (view, crop) = self.picture;
        at_depth!(view.bits(), S => semi_planar::<S>(view, crop, out));
    }
}

/// [`Frame::write_planar`] for samples `S`.
fn write_planes<S: Kept>(view: View<'_>, crop: Crop, out: &mut dyn Write) -> std::io::Result<()> {
    let mut piece = vec![0; PIECE];
    let mut at = 0;
    for line in planar_lines::<S>(view, crop) {
        let bytes = size_of_val(line);
        if at + bytes > piece.len() {
            out.write_all(piece.get(..at).unwrap_or_default())?;
            at = 0;
            // A line longer than a piece, of a picture 32,768 samples wide or more.
            if bytes > piece.len() {
                piece.resize(bytes, 0);
            }
        }
        at = put_line(&mut piece, at, line, 0);
    }
    out.write_all(piece.get(..at).unwrap_or_default())
}

/// The lines of the `crop` part of `picture`, those of Y, then of Cb, then of Cr; empty where the
/// picture has none.
fn planar_lines<'a, S: Kept>(picture: View<'a>, crop: Crop) -> impl Iterator<Item = &'a [S]> {
    let [left, top, w, h] = crop;
    let luma = (top..top + h).map(move |y| {
        let line: &[S] = picture.luma(y);
        line.get(left..left + w).unwrap_or_default()
    });
    let (cl, ct, cwid, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    let chroma = (0..2).flat_map(move |comp| {
        (ct..ct + ch).map(move |y| {
            let line: &[S] = picture.chroma(comp, y);
            line.get(cl..cl + cwid).unwrap_or_default()
        })
    });
    luma.chain(chroma)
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

/// Writes the samples of `line` over `out` from `at`: bytes at 8 bits, and above two bytes each,
/// little endian, `up` bits up. Gives where they end; a line that doesn't fit isn't written.
fn put_line<S: Kept>(out: &mut [u8], at: usize, line: &[S], up: u32) -> usize {
    let end = at + size_of_val(line);
    let Some(row) = out.get_mut(at..end) else {
        return at;
    };
    if S::BITS == 8 {
        for (d, s) in row.iter_mut().zip(line) {
            *d = s.int() as u8;
        }
    } else {
        for (d, &s) in row.as_chunks_mut::<2>().0.iter_mut().zip(line) {
            *d = two_bytes(s, up);
        }
    }
    end
}

/// Makes `out` as long as the samples of the `crop` part of a picture of samples `S`. What it
/// held stays, to be written over: zeroing it for every frame would write it all twice.
fn size_for<S>(out: &mut Vec<u8>, [_, _, w, h]: Crop) {
    let samples = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
    out.resize(samples * size_of::<S>(), 0);
}

/// How far up P010 has samples `S`: at the top of 16 bits.
const fn to_top<S: Kept>() -> u32 {
    16 - S::BITS
}

/// A sample above 8 bits as two bytes, little endian, `up` bits up.
#[inline(always)]
fn two_bytes<S: Kept>(s: S, up: u32) -> [u8; 2] {
    ((s.int() as u16) << up).to_le_bytes()
}

/// Writes the `crop` part of `picture`, a frame which is finished, to `out` as three planes, Y,
/// Cb then Cr: each line copied as it is, with nothing to interleave.
pub(crate) fn planar<S: Kept>(picture: View<'_>, crop: Crop, out: &mut Vec<u8>) {
    size_for::<S>(out, crop);
    let mut at = 0;
    for line in planar_lines::<S>(picture, crop) {
        at = put_line(out, at, line, 0);
    }
    out.truncate(at);
}

/// Writes the `crop` part of `picture`, a frame which is finished, to `out`: as NV12 at 8 bits,
/// as P010 above.
pub(crate) fn semi_planar<S: Kept>(picture: View<'_>, crop: Crop, out: &mut Vec<u8>) {
    let [left, top, w, h] = crop;
    size_for::<S>(out, crop);
    let mut at = 0;
    for y in top..top + h {
        let line: &[S] = picture.luma(y);
        let line = line.get(left..left + w).unwrap_or_default();
        at = put_line(out, at, line, to_top::<S>());
    }
    let (cl, ct, cwid, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    let bytes = size_of::<S>();
    for y in ct..ct + ch {
        let cb: &[S] = picture.chroma(0, y);
        let cr: &[S] = picture.chroma(1, y);
        let cb = cb.get(cl..cl + cwid).unwrap_or_default();
        let cr = cr.get(cl..cl + cwid).unwrap_or_default();
        let end = at + 2 * bytes * cb.len().min(cr.len());
        let Some(row) = out.get_mut(at..end) else {
            continue;
        };
        at = end;
        put_pairs(row, [cb, cr]);
    }
    out.truncate(at);
}

/// Writes the samples of a line of Cb and one of Cr in turns to `row`, as NV12 or P010 has them.
fn put_pairs<S: Kept>(row: &mut [u8], [cb, cr]: [&[S]; 2]) {
    let both = cb.iter().zip(cr);
    if S::BITS > 8 {
        let up = to_top::<S>();
        for (pair, (&u, &v)) in row.as_chunks_mut::<4>().0.iter_mut().zip(both) {
            let ([a, b], [c, d]) = (two_bytes(u, up), two_bytes(v, up));
            *pair = [a, b, c, d];
        }
        return;
    }
    for (pair, (&u, &v)) in row.as_chunks_mut::<2>().0.iter_mut().zip(both) {
        *pair = [u.int() as u8, v.int() as u8];
    }
}

#[cfg(test)]
mod tests {
    use pieria_core::Limits;
    use pieria_headers::nal::annex_b;

    use super::*;
    use crate::Decoder;

    /// A part that starts neither at the top nor at the left is read there, row by row as whole.
    #[test]
    fn rows_are_those_of_the_part_put_out() {
        let mut d = Decoder::new(&Limits::default());
        d.set_in_place(true);
        let mut frames = 0;
        let mut sink = |f: &Frame<'_>| {
            let f = Frame {
                picture: (f.picture.0, [6, 10, 50, 30]),
                ..*f
            };
            let mut whole = Vec::new();
            f.pack(&mut whole);
            let mut rows = vec![0; whole.len()];
            for (n, row) in rows.chunks_mut(50).enumerate() {
                f.row(n >= 30, if n < 30 { n } else { n - 30 }, row);
            }
            assert!(rows == whole && rows.len() == 50 * 45);
            frames += 1;
            Ok(())
        };
        for nal in annex_b(include_bytes!("../tests/files/crop-122x92.h264")) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        assert!(frames > 0);
    }
}
