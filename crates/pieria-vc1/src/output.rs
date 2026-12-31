//! What the decoder gives out: each picture in display order with what the display process
//! needs to know of it, and counts of what the decoder did.

use pieria_headers::vc1::{FrameCoding, PictureType, Profile};

use crate::frame::Frame;

/// What a decoded frame's header said, kept with the frame until it goes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Meta {
    pub(crate) kind: PictureType,
    pub(crate) coding: FrameCoding,
    pub(crate) size: (u32, u32),
    pub(crate) stream: Stream,
    pub(crate) top_field_first: bool,
    pub(crate) repeat_first_field: bool,
    pub(crate) repeat_frames: u8,
    pub(crate) concealed: u32,
    pub(crate) tag: Option<u64>,
    /// `RANGEREDFRM`: the samples are kept at half range and doubled as they go out.
    pub(crate) range_reduced: bool,
    /// `RANGE_MAPY` and `RANGE_MAPUV`, where the entry point has them.
    pub(crate) range_map: [Option<u8>; 2],
}

/// What a picture's sequence says of the whole stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stream {
    /// The profile.
    pub profile: Profile,
    /// `LEVEL`, as the sequence header or annex L's sequence layer codes it.
    pub level: u8,
    /// The largest coded width and height in the sequence.
    pub max_size: (u32, u32),
    /// Whether the sequence is interlaced: `INTERLACE` without `PSF`.
    pub interlaced: bool,
}

/// A decoded picture as the decoder gives it out, in display order.
#[derive(Debug, Clone, Copy)]
pub struct Picture<'a> {
    /// What its sequence says of the stream.
    pub stream: Stream,
    /// The type of the frame's picture, or of its first field.
    pub kind: PictureType,
    /// How the frame was coded: progressive, as an interlaced frame, or as two fields.
    pub coding: FrameCoding,
    /// The coded width and height in luma samples.
    pub size: (u32, u32),
    /// `TFF`: the top field is the first of the two; true where the stream doesn't say.
    pub top_field_first: bool,
    /// `RFF`: the first field is shown again after the second.
    pub repeat_first_field: bool,
    /// `RPTFRM`: how many more times a progressive frame is shown.
    pub repeat_frames: u8,
    /// How many of its macroblocks were concealed, as damage left them.
    pub concealed: u32,
    /// The tag of the unit its frame started in ([`Decoder::set_tag`]).
    ///
    /// [`Decoder::set_tag`]: crate::Decoder::set_tag
    pub tag: Option<u64>,
    /// The entry point's `RANGE_MAPY` and `RANGE_MAPUV`, where it has them: the samples are
    /// scaled by them already unless [`Decoder::leave_range_mapping`] was called.
    ///
    /// [`Decoder::leave_range_mapping`]: crate::Decoder::leave_range_mapping
    pub range_map: [Option<u8>; 2],
    planes: [&'a [u8]; 3],
    stride: [usize; 3],
}

impl<'a> Picture<'a> {
    pub(crate) fn new(
        meta: &Meta,
        range_map: [Option<u8>; 2],
        planes: [&'a [u8]; 3],
        frame: &Frame,
    ) -> Self {
        Self {
            stream: meta.stream,
            kind: meta.kind,
            coding: meta.coding,
            size: meta.size,
            top_field_first: meta.top_field_first,
            repeat_first_field: meta.repeat_first_field,
            repeat_frames: meta.repeat_frames,
            concealed: meta.concealed,
            tag: meta.tag,
            range_map,
            planes,
            stride: frame.stride,
        }
    }

    /// The width and height of plane `plane` (0 luma, 1 Cb, 2 Cr): the colour difference
    /// planes are half the luma's each way, rounded up.
    pub fn plane_size(&self, plane: usize) -> (usize, usize) {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        if plane == 0 {
            (w, h)
        } else {
            (w.div_ceil(2), h.div_ceil(2))
        }
    }

    /// The lines of plane `plane`, top to bottom.
    pub fn lines(&self, plane: usize) -> impl Iterator<Item = &'a [u8]> + 'a {
        let (w, h) = self.plane_size(plane);
        let stride = self.stride.get(plane).copied().unwrap_or(0).max(1);
        let data: &'a [u8] = self.planes.get(plane).copied().unwrap_or_default();
        data.chunks(stride)
            .take(h)
            .map(move |line| line.get(..w).unwrap_or(line))
    }
}

/// What a decoder has done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Pictures decoded: frames, and field pictures one each.
    pub pictures: u64,
    /// Frames given out.
    pub frames: u64,
    /// Pictures passed over because a frame they predict from wasn't there, or because no
    /// sequence header or entry point had come.
    pub skipped: u64,
    /// Pictures whose header didn't read.
    pub dropped: u64,
    /// Slices (or whole pictures without slices) that couldn't be decoded to their end.
    pub damaged_slices: u64,
    /// Macroblocks concealed.
    pub concealed: u64,
}
