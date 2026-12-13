//! NVENC's AV1 output, checked and put together as temporal units of OBUs in the low overhead
//! bitstream format (AV1 specification 5.2, 5.3 and 7.5). The driver is trusted no more than a
//! file: its sequence header must describe the stream asked for, and each picture is read with
//! `pieria-headers`' AV1 stream reader, from a fresh reader at each segment's key frame, so a
//! frame referring to anything before its segment's key frame is refused.
//!
//! Pieria writes each temporal unit's temporal delimiter itself, and the sequence header before
//! each key frame (NVENC is asked for none), so every segment starts as a stream may.

use pieria_core::Limits;
use pieria_headers::av1::{FrameType, SequenceHeader, Stream, kind, obus_within, parse_sequence};

use crate::{Codec, Error, Settings};

/// A temporal delimiter OBU: its header (`obu_type` 2, `obu_has_size_field`) and a size of 0.
pub(crate) const TEMPORAL_DELIMITER: [u8; 2] = [0x12, 0x00];

const NO_KEY_FRAME: &str = "a segment that doesn't start with a key frame";

/// `obu_has_size_field`'s bit in an OBU header, which the low overhead format requires.
const HAS_SIZE: u8 = 0x02;

/// What the driver gave as the stream's sequence header, checked: one sequence header OBU,
/// after a temporal delimiter or not, for AV1 Main profile, 4:2:0 at `codec`'s depth, for frames
/// of `settings`' size. Gives the sequence header OBU alone.
pub(crate) fn check_sequence_header(
    data: &[u8],
    codec: Codec,
    settings: &Settings,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let unreadable = |_| Error::Driver("a sequence header that can't be read");
    let obus = obus_within(data, limits).map_err(unreadable)?;
    let header = match obus.as_slice() {
        [obu] | [_, obu] if obu.obu_type == kind::SEQUENCE_HEADER => obu,
        _ => return Err(Error::Driver("a sequence header other than one OBU")),
    };
    if obus.len() == 2 && obus.first().map(|o| o.obu_type) != Some(kind::TEMPORAL_DELIMITER) {
        return Err(Error::Driver("a sequence header other than one OBU"));
    }
    let bytes = data
        .get(header.offset..header.payload_offset + header.payload.len())
        .ok_or(Error::Driver("a sequence header past its data"))?;
    if bytes.first().is_none_or(|b| b & HAS_SIZE == 0) {
        return Err(Error::Driver("a sequence header without its size"));
    }
    let sequence = parse_sequence(header.payload).map_err(unreadable)?;
    if !describes(&sequence, codec, settings) {
        return Err(Error::Driver(
            "a sequence header for another profile, format or size",
        ));
    }
    Ok(bytes.to_vec())
}

/// Whether `s` is a sequence header for AV1 Main profile, 4:2:0 at `codec`'s depth, for frames
/// of `settings`' size.
fn describes(s: &SequenceHeader, codec: Codec, settings: &Settings) -> bool {
    let c = s.color_config;
    s.seq_profile == 0
        && !s.still_picture
        && !s.reduced_still_picture_header
        && c.bit_depth() == codec.bit_depth()
        && !c.mono_chrome
        && c.subsampling_x
        && c.subsampling_y
        && u32::from(s.max_frame_width_minus_1) + 1 >= settings.width
        && u32::from(s.max_frame_height_minus_1) + 1 >= settings.height
}

/// The temporal units of a stream as they're written, each checked as it's read.
pub(crate) struct Units {
    stream: Stream,
    size: (u32, u32),
    limits: Limits,
}

impl Units {
    /// Units of pictures of `settings`' size, within `limits`.
    pub(crate) fn new(settings: &Settings, limits: &Limits) -> Self {
        Self {
            stream: Stream::new(),
            size: (settings.width, settings.height),
            limits: *limits,
        }
    }

    /// Appends to `out` the temporal unit of one picture the driver encoded, `picture`: a
    /// temporal delimiter, `sequence_header` if the picture starts a segment, then the
    /// picture's own OBUs, less any temporal delimiter the driver wrote. The unit must show one
    /// frame of the size asked for: a key frame if it starts a segment, an inter frame
    /// otherwise.
    pub(crate) fn push(
        &mut self,
        sequence_header: &[u8],
        picture: &[u8],
        starts_segment: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let unreadable = |_| Error::Driver("a picture's OBUs can't be read");
        let at = out.len();
        out.extend_from_slice(&TEMPORAL_DELIMITER);
        if starts_segment {
            out.extend_from_slice(sequence_header);
        }
        for obu in obus_within(picture, &self.limits).map_err(unreadable)? {
            let bytes = picture
                .get(obu.offset..obu.payload_offset + obu.payload.len())
                .unwrap_or_default();
            if bytes.first().is_none_or(|b| b & HAS_SIZE == 0) {
                return Err(Error::Driver("an OBU without its size"));
            }
            match obu.obu_type {
                kind::TEMPORAL_DELIMITER => {}
                kind::FRAME_HEADER
                | kind::TILE_GROUP
                | kind::FRAME
                | kind::METADATA
                | kind::PADDING => out.extend_from_slice(bytes),
                _ => {
                    return Err(Error::Driver(
                        "an OBU that isn't a frame, its header or tiles, metadata or padding",
                    ));
                }
            }
        }
        if starts_segment {
            self.stream = Stream::new();
        }
        let unit = out.get(at..).unwrap_or_default();
        self.check(unit, starts_segment)
    }

    /// Reads `unit` and checks the one frame it shows.
    fn check(&mut self, unit: &[u8], starts_segment: bool) -> Result<(), Error> {
        let frames = self
            .stream
            .temporal_unit(unit, &self.limits)
            .map_err(|_| Error::Driver("a picture that doesn't follow from its segment"))?;
        let [frame] = frames.as_slice() else {
            // The reader passes over frames before a key frame, as a decoder starting there would.
            return Err(Error::Driver(if starts_segment && frames.is_empty() {
                NO_KEY_FRAME
            } else {
                "a picture of other than one frame"
            }));
        };
        let shown = frame
            .shown
            .as_ref()
            .filter(|_| frame.decode.is_some())
            .ok_or(Error::Driver("a picture that isn't a frame shown"))?;
        if (shown.width, shown.height) != self.size || shown.render_size != self.size {
            return Err(Error::Driver("a frame of another size"));
        }
        match (starts_segment, shown.frame_type) {
            (true, FrameType::Key) | (false, FrameType::Inter) => Ok(()),
            (true, _) => Err(Error::Driver(NO_KEY_FRAME)),
            (false, _) => Err(Error::Driver("an intra frame inside a segment")),
        }
    }
}

#[cfg(test)]
mod tests;
