//! Pictures handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides
//! its pictures ([`Stats`]).

use crate::sample::Kept;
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
    pub data: &'a [u8],
    /// Its `PicOrderCnt()`.
    pub order: i32,
    /// The tag the caller gave the unit holding the picture's first slice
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

/// Appends the samples of `line` to `out`: bytes at 8 bits, and above two bytes each, little
/// endian, `up` bits up.
fn append<S: Kept>(out: &mut Vec<u8>, line: &[S], up: u32) {
    if S::BITS == 8 {
        out.extend(line.iter().map(|s| s.int() as u8));
        return;
    }
    let at = out.len();
    out.resize(at + 2 * line.len(), 0);
    let row = out.get_mut(at..).unwrap_or_default();
    for (d, &s) in row.as_chunks_mut::<2>().0.iter_mut().zip(line) {
        *d = two_bytes(s, up);
    }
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
    let [left, top, w, h] = crop;
    out.clear();
    for y in top..top + h {
        let line: &[S] = picture.luma(y);
        append(out, line.get(left..left + w).unwrap_or_default(), 0);
    }
    let (cl, ct, cwid, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    for comp in 0..2 {
        for y in ct..ct + ch {
            let line: &[S] = picture.chroma(comp, y);
            append(out, line.get(cl..cl + cwid).unwrap_or_default(), 0);
        }
    }
}

/// Writes the `crop` part of `picture`, a frame which is finished, to `out`: as NV12 at 8 bits,
/// as P010 above.
pub(crate) fn semi_planar<S: Kept>(picture: View<'_>, crop: Crop, out: &mut Vec<u8>) {
    let [left, top, w, h] = crop;
    out.clear();
    for y in top..top + h {
        let line: &[S] = picture.luma(y);
        append(
            out,
            line.get(left..left + w).unwrap_or_default(),
            to_top::<S>(),
        );
    }
    let (cl, ct, cwid, ch) = (left / 2, top / 2, w.div_ceil(2), h.div_ceil(2));
    let (bytes, up) = (if S::BITS > 8 { 2 } else { 1 }, to_top::<S>());
    for y in ct..ct + ch {
        let cb: &[S] = picture.chroma(0, y);
        let cr: &[S] = picture.chroma(1, y);
        let cb = cb.get(cl..cl + cwid).unwrap_or_default();
        let cr = cr.get(cl..cl + cwid).unwrap_or_default();
        let at = out.len();
        out.resize(at + 2 * bytes * cb.len().min(cr.len()), 0);
        let row = out.get_mut(at..).unwrap_or_default();
        if S::BITS > 8 {
            for (pair, (&u, &v)) in row.as_chunks_mut::<4>().0.iter_mut().zip(cb.iter().zip(cr)) {
                let ([a, b], [c, d]) = (two_bytes(u, up), two_bytes(v, up));
                *pair = [a, b, c, d];
            }
            continue;
        }
        for (pair, (&u, &v)) in row.as_chunks_mut::<2>().0.iter_mut().zip(cb.iter().zip(cr)) {
            *pair = [u.int() as u8, v.int() as u8];
        }
    }
}
