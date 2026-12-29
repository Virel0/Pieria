//! What the decoder gives out.

use crate::frame::Frame;
use crate::headers::{PictureType, Sequence};

/// What a frame's picture said, kept with the frame until it goes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Meta {
    pub(crate) kind: PictureType,
    pub(crate) time: i64,
    pub(crate) top_field_first: bool,
    pub(crate) concealed: u32,
    pub(crate) tag: Option<u64>,
}

/// A frame as the decoder gives it out, in display order.
#[derive(Debug, Clone, Copy)]
pub struct Picture<'a> {
    /// The stream the frame belongs to.
    pub sequence: &'a Sequence,
    /// How its picture was coded.
    pub kind: PictureType,
    /// When it is shown, in the sequence's ticks, by the stream's own clock.
    pub time: i64,
    /// Whether its top field is shown first, in an interlaced stream.
    pub top_field_first: bool,
    /// How many of its macroblocks couldn't be read.
    pub concealed: u32,
    /// The tag of the bytes its picture's header came in ([`Decoder::set_tag`]).
    ///
    /// [`Decoder::set_tag`]: crate::Decoder::set_tag
    pub tag: Option<u64>,
    frame: &'a Frame,
}

impl<'a> Picture<'a> {
    pub(crate) fn new(sequence: &'a Sequence, meta: &Meta, frame: &'a Frame) -> Self {
        Self {
            sequence,
            kind: meta.kind,
            time: meta.time,
            top_field_first: meta.top_field_first,
            concealed: meta.concealed,
            tag: meta.tag,
            frame,
        }
    }

    /// The width and height shown of plane `plane`: 0 luma, 1 Cb, 2 Cr, the chroma planes half as
    /// wide and high, rounded up.
    pub fn size(&self, plane: usize) -> (usize, usize) {
        let (w, h) = (self.sequence.width as usize, self.sequence.height as usize);
        if plane == 0 {
            (w, h)
        } else {
            (w.div_ceil(2), h.div_ceil(2))
        }
    }

    /// The lines shown of plane `plane`, top to bottom.
    pub fn lines(&self, plane: usize) -> impl Iterator<Item = &'a [u8]> + 'a {
        let (w, h) = self.size(plane);
        let view = self.frame.view(plane);
        view.data
            .chunks(view.stride.max(1))
            .take(h)
            .map(move |line| line.get(..w).unwrap_or(line))
    }
}

/// What a decoder has done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Pictures decoded.
    pub pictures: u64,
    /// Frames given out.
    pub frames: u64,
    /// Pictures passed over because a frame they are predicted from wasn't there.
    pub skipped: u64,
    /// Pictures without data, which leave the frame before them on show.
    pub empty: u64,
    /// Packets that couldn't be read to their end.
    pub damaged: u64,
    /// Macroblocks that couldn't be read, or that no packet held.
    pub concealed: u64,
}
