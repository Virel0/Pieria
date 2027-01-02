//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use std::io::Write;
use std::sync::Arc;

use crate::frame::Frame as Picture;
use crate::sample::{Kept, at_depth};
use crate::store::{Samples, Stored, View};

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
    /// [`Frame::row`], [`Frame::pack`] and [`Frame::retain`].
    pub data: &'a [u8],
    /// Its `PicOrderCnt()`.
    pub order: i32,
    /// The tag the caller gave the unit holding the picture's first slice
    /// ([`Decoder::set_tag`](crate::Decoder::set_tag)), if any.
    pub tag: Option<u64>,
    /// The picture itself, finished, and the part of it handed on.
    pub(crate) picture: (View<'a>, Crop),
    /// Where it is kept.
    pub(crate) stored: &'a Stored,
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
        let [left, top, ..] = self.crop;
        let part = if plane == 0 { 1 } else { 2 };
        let stride = self.picture.width() / part;
        let planes = self.picture.whole_planes::<u8>().unwrap_or_default();
        let samples = planes.get(plane).copied().unwrap_or_default();
        let start = top / part * stride + left / part;
        (samples.get(start..).unwrap_or_default(), stride)
    }
}

/// A picture of 8 bits kept as [`Retained`] is, its fields decoded together or apart.
#[derive(Debug, Clone)]
pub struct RetainedFields {
    /// The picture of each field, one for both where they were decoded together.
    fields: [Arc<Picture>; 2],
    together: bool,
    crop: Crop,
}

impl RetainedFields {
    /// The samples of luma (`plane` 0), Cb (1) or Cr (2) in each of the two fields, those of the first line
    /// put out and of the second, from there on, and how many it is from one line of a field to its next.
    pub fn plane(&self, plane: usize) -> ([&[u8]; 2], usize) {
        let [left, top, ..] = self.crop;
        let part = if plane == 0 { 1 } else { 2 };
        let [one, _] = &self.fields;
        let wide = one.width() / part;
        let of = |line: usize| {
            let line = top / part + line;
            let (picture, line) = match (self.together, &self.fields) {
                (true, [both, _]) => (both, line),
                (_, [top, _]) if line.is_multiple_of(2) => (top, line / 2),
                (_, [_, bottom]) => (bottom, line / 2),
            };
            let planes = picture.whole_planes::<u8>().unwrap_or_default();
            let samples = planes.get(plane).copied().unwrap_or_default();
            samples.get(line * wide + left / part..).unwrap_or_default()
        };
        ([of(0), of(1)], if self.together { 2 * wide } else { wide })
    }

    /// The same picture with its lines in one buffer, if they are.
    pub fn whole(&self) -> Option<Retained> {
        let [picture, _] = &self.fields;
        self.together.then(|| Retained {
            picture: Arc::clone(picture),
            crop: self.crop,
        })
    }
}

/// Whether all of the picture is there, with 8 bits a sample.
fn complete(picture: &Picture) -> bool {
    let planes = picture.whole_planes::<u8>();
    planes.is_some_and(|[y, ..]| y.len() == picture.width() * picture.height())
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

    /// Writes the frame's samples to `out` as NV12 or P010, as `data` holds them where the decoder
    /// wasn't asked for another form, read from the decoded picture rather than from a copy of
    /// all of it: the luma plane as it lies there where its lines follow one another, the rest
    /// a piece at a time. Gives the writer's error.
    pub fn write_packed(&self, out: &mut dyn Write) -> std::io::Result<()> {
        let (view, crop) = self.picture;
        at_depth!(view.bits(), S => write_semi_planar::<S>(view, crop, out))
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

    /// Row `y` of luma (`plane` 0), Cb (1) or Cr (2) in the decoded picture itself; none above 8
    /// bits, or where the frame has no such row.
    pub fn line(&self, plane: usize, y: usize) -> Option<&[u8]> {
        let (view, [left, top, w, h]) = self.picture;
        if view.bits() != 8 {
            return None;
        }
        let Some(comp) = plane.checked_sub(1) else {
            let line: &[u8] = (y < h).then(|| view.luma(top + y))?;
            return line.get(left..left + w);
        };
        let (left, wide) = (left / 2, w.div_ceil(2));
        let line: &[u8] =
            (y < h.div_ceil(2) && comp < 2).then(|| view.chroma(comp, top / 2 + y))?;
        line.get(left..left + wide)
    }

    /// Puts the whole frame in `out` as NV12 or P010, as `data` holds it where the decoder wasn't
    /// asked for another form.
    pub fn pack(&self, out: &mut Vec<u8>) {
        let (view, crop) = self.picture;
        at_depth!(view.bits(), S => semi_planar::<S>(view, crop, out));
    }

    /// The picture itself, to be kept for longer than the frame; none above 8 bits, of a frame
    /// whose fields were decoded apart, or where decoding it stopped part way.
    pub fn retain(&self) -> Option<Retained> {
        let Samples::Frame(picture) = &self.stored.samples else {
            return None;
        };
        complete(picture).then(|| Retained {
            picture: Arc::clone(picture),
            crop: self.picture.1,
        })
    }

    /// The same of a frame whose fields may have been decoded apart, for a reader that takes each by itself.
    pub fn retain_fields(&self) -> Option<RetainedFields> {
        let (fields, together) = match &self.stored.samples {
            Samples::Frame(picture) => ([picture, picture], true),
            Samples::Fields([top, bottom]) => {
                let (top, bottom) = (top.as_ref(), bottom.as_ref());
                ([top.or(bottom)?, bottom.or(top)?], false)
            }
        };
        fields
            .iter()
            .all(|field| complete(field))
            .then(|| RetainedFields {
                fields: fields.map(Arc::clone),
                together,
                crop: self.picture.1,
            })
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

/// The luma samples of the `crop` part of `picture` as they lie in it, where they are bytes and
/// each line put out is followed by the next: a frame decoded as one, with nothing cropped at
/// its sides.
fn luma_as_it_lies<'a, S: Kept>(picture: View<'a>, [left, top, w, h]: Crop) -> Option<&'a [u8]> {
    let View::Whole(frame) = picture else {
        return None;
    };
    if S::BITS != 8 || left != 0 || w != frame.width() {
        return None;
    }
    let [luma, ..] = frame.whole_planes::<u8>()?;
    luma.get(top * w..(top + h) * w)
}

/// Makes room for `bytes` more in `piece`, filled up to `at`, by writing what it holds to `out`
/// where they don't fit. Gives where they go.
fn room(
    piece: &mut Vec<u8>,
    at: usize,
    bytes: usize,
    out: &mut dyn Write,
) -> std::io::Result<usize> {
    if at + bytes <= piece.len() {
        return Ok(at);
    }
    out.write_all(piece.get(..at).unwrap_or_default())?;
    // A line longer than a piece, of a picture 32,768 samples wide or more.
    if bytes > piece.len() {
        piece.resize(bytes, 0);
    }
    Ok(0)
}

/// [`Frame::write_packed`] for samples `S`: what [`semi_planar`] puts in one buffer, written.
fn write_semi_planar<S: Kept>(
    picture: View<'_>,
    crop: Crop,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let [left, top, w, h] = crop;
    let mut piece = vec![0; PIECE];
    let mut at = 0;
    match luma_as_it_lies::<S>(picture, crop) {
        Some(luma) => out.write_all(luma)?,
        None => {
            for y in top..top + h {
                let line: &[S] = picture.luma(y);
                let line = line.get(left..left + w).unwrap_or_default();
                at = room(&mut piece, at, size_of_val(line), out)?;
                at = put_line(&mut piece, at, line, to_top::<S>());
            }
        }
    }
    let (cl, ct, cwid, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    for y in ct..ct + ch {
        let cb: &[S] = picture.chroma(0, y);
        let cr: &[S] = picture.chroma(1, y);
        let cb = cb.get(cl..cl + cwid).unwrap_or_default();
        let cr = cr.get(cl..cl + cwid).unwrap_or_default();
        let bytes = 2 * size_of::<S>() * cb.len().min(cr.len());
        at = room(&mut piece, at, bytes, out)?;
        if let Some(row) = piece.get_mut(at..at + bytes) {
            put_pairs(row, [cb, cr]);
            at += bytes;
        }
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

    /// Every frame of `stream` written from its picture is the frame packed, whole (its luma
    /// then written as it lies, where it may be) and in part, and so is the decoder's own copy.
    fn written_is_packed(stream: &[u8]) {
        let frames = |in_place: bool| {
            let mut d = Decoder::new(&Limits::default());
            d.set_in_place(in_place);
            let mut all = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                let [_, _, w, h] = f.picture.1;
                for crop in [f.picture.1, [2, 2, w - 4, h - 2]] {
                    let f = Frame {
                        picture: (f.picture.0, crop),
                        ..*f
                    };
                    let (mut packed, mut written) = (Vec::new(), Vec::new());
                    f.pack(&mut packed);
                    f.write_packed(&mut written).unwrap();
                    assert!(written == packed && !packed.is_empty());
                }
                let mut written = Vec::new();
                f.write_packed(&mut written).unwrap();
                all.push((written, f.data.to_vec()));
                Ok(())
            };
            for nal in annex_b(stream) {
                d.push(nal, &mut sink).unwrap();
            }
            d.finish(&mut sink).unwrap();
            all
        };
        let (held, copied) = (frames(true), frames(false));
        assert!(!copied.is_empty() && held.len() == copied.len());
        for ((written, none), (again, data)) in held.iter().zip(&copied) {
            assert!(none.is_empty() && written == data && again == data);
        }
    }

    /// At 8 bits, frames and fields decoded apart, and at 10 bits.
    #[test]
    fn frames_written_from_the_picture_are_the_frames_packed() {
        written_is_packed(include_bytes!("../tests/files/cabac-idc1.h264"));
        written_is_packed(include_bytes!("../tests/files/paff-fields.h264"));
        written_is_packed(include_bytes!("../tests/files/deep/ten-cabac.264"));
    }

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
            // Written from the picture, it is what is packed.
            let mut written = Vec::new();
            f.write_packed(&mut written).unwrap();
            assert!(written == whole);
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
        for nal in annex_b(include_bytes!("../tests/files/crop-122x92.h264")) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        assert!(frames > 0);
        written_is_packed(include_bytes!("../tests/files/crop-122x92.h264"));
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

    /// Kept past the decoder, each line of each field is the one put out: of frames, and of fields decoded
    /// apart, which aren't kept as one.
    #[test]
    fn fields_kept_have_the_lines_put_out() {
        let files: [(&[u8], bool); 3] = [
            (include_bytes!("../tests/files/cabac-idc1.h264"), true),
            (include_bytes!("../tests/files/paff-fields.h264"), false),
            (include_bytes!("../tests/files/crop-122x92.h264"), true),
        ];
        for (stream, together) in files {
            let mut d = Decoder::new(&Limits::default());
            d.set_in_place(true);
            let mut kept = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                let fields = f.retain_fields().unwrap();
                assert_eq!(fields.whole().is_some(), together);
                assert_eq!(f.retain().is_some(), together);
                let [w, h] = f.size.map(|side| side as usize);
                let planes = [
                    (w, h),
                    (w.div_ceil(2), h.div_ceil(2)),
                    (w.div_ceil(2), h.div_ceil(2)),
                ];
                let lines = planes
                    .iter()
                    .enumerate()
                    .flat_map(|(plane, &(wide, high))| (0..high).map(move |y| (plane, wide, y)));
                let lines: Vec<_> = lines
                    .map(|(plane, wide, y)| (plane, wide, y, f.line(plane, y).unwrap().to_vec()))
                    .collect();
                kept.push((fields, lines));
                Ok(())
            };
            for nal in annex_b(stream) {
                d.push(nal, &mut sink).unwrap();
            }
            d.finish(&mut sink).unwrap();
            drop(d);
            assert!(!kept.is_empty());
            for (fields, lines) in kept {
                for (plane, wide, y, want) in lines {
                    let (of, stride) = fields.plane(plane);
                    assert!(of[y % 2][y / 2 * stride..][..wide] == want, "{plane} {y}");
                }
            }
        }
    }
}
