//! What the decoder gives out: each frame in display order with what the display process
//! needs of its picture coding extension (H.262 7.12), and counts of what it did.

use std::sync::Arc;

use crate::frame::Planes;
use crate::headers::{ChromaFormat, PictureType, Sequence};

/// What a decoded frame's pictures said, kept with the frame until it goes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Meta {
    pub(crate) kind: PictureType,
    pub(crate) temporal_reference: u16,
    pub(crate) progressive_frame: bool,
    pub(crate) top_field_first: bool,
    pub(crate) repeat_first_field: bool,
    pub(crate) field_pictures: bool,
    pub(crate) concealed: u32,
    pub(crate) tag: Option<u64>,
}

/// A decoded frame and what its pictures said.
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub(crate) planes: Arc<Planes>,
    pub(crate) meta: Meta,
}

/// A frame as the decoder gives it out: its displayable part, `width` by `height` luma
/// samples, top-left in the coded frame (6.3.3).
#[derive(Debug, Clone, Copy)]
pub struct Picture<'a> {
    /// The sequence the frame belongs to.
    pub sequence: &'a Sequence,
    /// The coding type of the frame's (first) picture.
    pub kind: PictureType,
    /// Its `temporal_reference`.
    pub temporal_reference: u16,
    /// `progressive_frame`: the two fields are of the same instant.
    pub progressive_frame: bool,
    /// `top_field_first`.
    pub top_field_first: bool,
    /// `repeat_first_field`: the frame lasts three field periods (two or three frame periods
    /// in a progressive sequence, as `top_field_first` says).
    pub repeat_first_field: bool,
    /// Whether the frame was coded as two field pictures.
    pub field_pictures: bool,
    /// How many of its macroblocks were concealed, as damage or missing slices left them.
    pub concealed: u32,
    /// The tag of the bytes its first picture's header came in ([`Decoder::set_tag`]).
    ///
    /// [`Decoder::set_tag`]: crate::Decoder::set_tag
    pub tag: Option<u64>,
    planes: &'a Planes,
}

impl<'a> Picture<'a> {
    pub(crate) fn new(sequence: &'a Sequence, frame: &'a Frame) -> Self {
        let m = frame.meta;
        Self {
            sequence,
            kind: m.kind,
            temporal_reference: m.temporal_reference,
            progressive_frame: m.progressive_frame,
            top_field_first: m.top_field_first,
            repeat_first_field: m.repeat_first_field,
            field_pictures: m.field_pictures,
            concealed: m.concealed,
            tag: m.tag,
            planes: &frame.planes,
        }
    }

    /// The width and height of plane `plane` (0 luma, 1 Cb, 2 Cr) as displayed: the chroma
    /// planes are half as wide, rounded up, and in 4:2:0 half as high.
    pub fn size(&self, plane: usize) -> (usize, usize) {
        let (w, h) = (self.sequence.width as usize, self.sequence.height as usize);
        match (plane, self.sequence.chroma) {
            (0, _) => (w, h),
            (_, ChromaFormat::Yuv420) => (w.div_ceil(2), h.div_ceil(2)),
            (_, ChromaFormat::Yuv422) => (w.div_ceil(2), h),
        }
    }

    /// The displayed lines of plane `plane`, top to bottom.
    pub fn lines(&self, plane: usize) -> impl Iterator<Item = &'a [u8]> + 'a {
        let (w, h) = self.size(plane);
        let stride = self.planes.width.get(plane).copied().unwrap_or(0).max(1);
        let data = self
            .planes
            .data
            .get(plane)
            .map(Vec::as_slice)
            .unwrap_or_default();
        data.chunks(stride)
            .take(h)
            .map(move |line| line.get(..w).unwrap_or(line))
    }
}

/// What a decoder has done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Pictures decoded: frame pictures, and field pictures one each.
    pub pictures: u64,
    /// Frames given out.
    pub frames: u64,
    /// Pictures passed over because a frame they predict from wasn't there: those before the
    /// stream's first I-frame, and B-pictures of an open group of pictures the stream starts
    /// in.
    pub skipped: u64,
    /// B-pictures left out after a group of pictures header's `broken_link` (6.3.8).
    pub broken_link: u64,
    /// Slices that couldn't be decoded to their end.
    pub damaged_slices: u64,
    /// Macroblocks concealed: damaged, or in no slice.
    pub concealed: u64,
}
