//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use std::sync::Arc;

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
    /// sample two bytes, little endian, in the top ten bits. Empty where the decoder was asked to
    /// leave them where they are ([`Decoder::set_in_place`](crate::Decoder::set_in_place)), for
    /// [`Frame::row`], [`Frame::pack`] and [`Frame::retain`].
    pub data: &'a [u8],
    /// Its `PicOrderCntVal`.
    pub order: i32,
    /// The tag the caller gave the unit holding the picture's first slice segment
    /// ([`Decoder::set_tag`](crate::Decoder::set_tag)), if any.
    pub tag: Option<u64>,
    /// The picture itself, finished, and the part of it handed on.
    pub(crate) picture: (&'a Picture, Crop),
    /// Where it is kept.
    pub(crate) stored: &'a Arc<Picture>,
}

/// A picture of 8 bits kept past its [`Frame`], as others that predict from it keep it: finished, so
/// it changes no more, and its buffers go to a later picture once all have let go of it.
#[derive(Debug, Clone)]
pub struct Retained {
    picture: Arc<Picture>,
    crop: Crop,
}

impl Retained {
    /// Its samples of luma (`plane` 0), Cb (1) or Cr (2), from the first one put out on, and how many
    /// it is from one line to the next.
    pub fn plane(&self, plane: usize) -> (&[u8], usize) {
        let [left, top, ..] = part(self.crop, plane);
        let view = self.picture.view(plane);
        let samples = match view.samples {
            Part::Bytes(samples) => samples.get(view.at(left, top)..),
            Part::Words(_) => None,
        };
        (samples.unwrap_or_default(), view.width)
    }
}

impl Frame<'_> {
    /// Writes row `y` of luma, or of Cb and Cr in turns (`chroma`), to `out` as NV12 or P010 has
    /// it, read from the decoded picture; nothing where the frame has no such row. Unlike
    /// [`Frame::pack`] it writes to the processor's caches, for a reader that comes at once.
    pub fn row(&self, chroma: bool, y: usize, out: &mut [u8]) {
        let (picture, [left, top, w, h]) = self.picture;
        let up = 16u32.saturating_sub(picture.bit_depth);
        let line = |c: usize| {
            let sub = usize::from(c > 0);
            let view = picture.view(c);
            let at = view.at(left >> sub, (top >> sub) + y);
            (view.samples, at..at + if c > 0 { w.div_ceil(2) } else { w })
        };
        if y >= if chroma { h.div_ceil(2) } else { h } {
            return;
        }
        if !chroma {
            match line(0) {
                (Part::Bytes(s), at) => {
                    let from = s.get(at).unwrap_or_default();
                    out.iter_mut().zip(from).for_each(|(to, &from)| *to = from);
                }
                (Part::Words(s), at) => raised(s.get(at).unwrap_or_default(), up, out),
            }
            return;
        }
        match (line(1), line(2)) {
            ((Part::Bytes(u), at), (Part::Bytes(v), _)) => {
                let [u, v] = [u, v].map(|s| s.get(at.clone()).unwrap_or_default());
                pairs(u, v, 0, out);
            }
            ((Part::Words(u), at), (Part::Words(v), _)) => {
                let [u, v] = [u, v].map(|s| s.get(at.clone()).unwrap_or_default());
                pairs(u, v, up, out);
            }
            _ => {}
        }
    }

    /// Row `y` of luma (`plane` 0), Cb (1) or Cr (2) in the decoded picture itself; none above 8
    /// bits, or where the frame has no such row.
    pub fn line(&self, plane: usize, y: usize) -> Option<&[u8]> {
        let (picture, crop) = self.picture;
        let [left, top, w, h] = part(crop, plane);
        let view = picture.view(plane);
        let at = view.at(left, top + y);
        match view.samples {
            Part::Bytes(samples) if y < h => samples.get(at..at + w),
            _ => None,
        }
    }

    /// Puts the whole frame in `out` as NV12 or P010, as `data` holds it otherwise.
    pub fn pack(&self, out: &mut Vec<u8>) {
        let (picture, crop) = self.picture;
        write(picture, crop, out);
    }

    /// The picture itself, to be kept for longer than the frame; none above 8 bits, or where
    /// decoding it stopped part way.
    pub fn retain(&self) -> Option<Retained> {
        let whole = |plane| {
            let view = self.stored.view(plane);
            matches!(view.samples, Part::Bytes(s) if s.len() >= view.width * view.height)
        };
        (0..3).all(whole).then(|| Retained {
            picture: Arc::clone(self.stored),
            crop: self.picture.1,
        })
    }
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
    /// the picture the stream started at. They predict from the
    /// nearest decoded reference instead, or the last picture decoded.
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

/// What of `plane` lies in `crop`: Cb and Cr have half as many samples a side.
fn part([left, top, w, h]: Crop, plane: usize) -> Crop {
    match plane {
        0 => [left, top, w, h],
        _ => [left / 2, top / 2, w.div_ceil(2), h.div_ceil(2)],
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
        let mut kept = Vec::new();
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
            // The same with Cb and Cr apart, lent a row at a time.
            let (luma, pairs) = whole.split_at(50 * 30);
            let of = |channel| pairs.iter().skip(channel).step_by(2);
            let want: Vec<u8> = luma.iter().chain(of(0)).chain(of(1)).copied().collect();
            let rows = |plane, high| (0..high).map(move |y| (plane, y));
            let rows = rows(0, 30).chain(rows(1, 15)).chain(rows(2, 15));
            let lent: Vec<&[u8]> = rows.map(|(plane, y)| f.line(plane, y).unwrap()).collect();
            assert!(lent.concat() == want);
            let past = [(0, 30), (1, 15), (2, 15), (3, 0)];
            assert!(past.iter().all(|&(plane, y)| f.line(plane, y).is_none()));
            kept.push((f.retain().unwrap(), want));
            frames += 1;
            Ok(())
        };
        for nal in annex_b(include_bytes!("../tests/files/crop-122x90.hevc")) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        assert!(frames > 0);
        // Kept until the decoder is gone, each is still what it was.
        drop(d);
        for (picture, want) in kept {
            let of = |(plane, w): (usize, usize)| {
                let (samples, stride) = picture.plane(plane);
                let lines = samples.chunks(stride).take(30 * w / 50);
                lines.flat_map(|line| line[..w].to_vec()).collect()
            };
            let got: Vec<Vec<u8>> = [(0, 50), (1, 25), (2, 25)].map(of).to_vec();
            assert!(got.concat() == want);
        }
    }
}
