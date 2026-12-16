//! What the driver writes, checked and put together as temporal units of OBUs in the low
//! overhead bitstream format (AV1 specification 5.2, 5.3 and 7.5), as NVENC's AV1 output is in
//! `pieria-nvenc`. The driver is trusted no more than a file: its sequence header must describe
//! the stream asked for, and each frame is read with `pieria-headers`' AV1 stream reader, from a
//! fresh reader at each segment's key frame, so a frame referring to anything before its
//! segment's key frame is refused.

use pieria_core::Limits;
use pieria_headers::av1::{FrameType, SequenceHeader, Stream, kind, obus_within, parse_sequence};

use super::super::{EncodeError, Plan};
use super::sequence_header;

/// A temporal delimiter OBU: its header (`obu_type` 2, `obu_has_size_field`) and a size of 0.
pub const TEMPORAL_DELIMITER: [u8; 2] = [0x12, 0x00];

/// `obu_has_size_field`'s bit in an OBU header, which the low overhead format requires.
const HAS_SIZE: u8 = 0x02;

const NO_KEY_FRAME: &str = "a segment that doesn't start with a key frame";

/// Checks the sequence header the driver encoded for `plan` (from
/// `vkGetEncodedVideoSessionParametersKHR`): one sequence header OBU with its size, whose
/// values the Vulkan specification forbids a driver to change are those Pieria asked for
/// ([`sequence_header`]): profile, still pictures, timing, frame IDs, order hints, film grain,
/// colour configuration, the operating point and its level. Frames must also be of the planned
/// size, as Pieria never sends another. Gives the OBU, and whether the driver changed any other
/// value.
pub fn check_sequence_header(
    data: &[u8],
    plan: &Plan,
    limits: &Limits,
) -> Result<(Vec<u8>, bool), EncodeError> {
    let unreadable = |_| EncodeError::Output("a sequence header that can't be read");
    let obus = obus_within(data, limits).map_err(unreadable)?;
    let [header] = obus.as_slice() else {
        return Err(EncodeError::Output("a sequence header other than one OBU"));
    };
    if header.obu_type != kind::SEQUENCE_HEADER {
        return Err(EncodeError::Output("a sequence header other than one OBU"));
    }
    let bytes = data
        .get(header.offset..header.payload_offset + header.payload.len())
        .ok_or(EncodeError::Output("a sequence header past its data"))?;
    if bytes.first().is_none_or(|b| b & HAS_SIZE == 0) {
        return Err(EncodeError::Output("a sequence header without its size"));
    }
    let got = parse_sequence(header.payload).map_err(unreadable)?;
    let asked = sequence_header(plan);
    if !kept(&got, &asked) {
        return Err(EncodeError::Output(
            "a sequence header with other values than Vulkan lets a driver change",
        ));
    }
    Ok((bytes.to_vec(), got != asked))
}

/// Whether `got` keeps what the Vulkan specification's "AV1 Encode Parameter Overrides" forbids
/// a driver to change in `asked`, besides the profile and the largest frame (which Pieria's
/// frames are, as it never overrides a frame's size).
fn kept(got: &SequenceHeader, asked: &SequenceHeader) -> bool {
    let (g, a) = (&got.color_config, &asked.color_config);
    let colour = g.mono_chrome == a.mono_chrome
        && g.color_range == a.color_range
        && g.bit_depth() == a.bit_depth()
        && g.subsampling_x == a.subsampling_x
        && g.subsampling_y == a.subsampling_y
        && g.color_primaries == a.color_primaries
        && g.transfer_characteristics == a.transfer_characteristics
        && g.matrix_coefficients == a.matrix_coefficients
        && g.chroma_sample_position == a.chroma_sample_position;
    colour
        && got.seq_profile == asked.seq_profile
        && got.still_picture == asked.still_picture
        && got.reduced_still_picture_header == asked.reduced_still_picture_header
        && got.timing_info == asked.timing_info
        && got.decoder_model_info == asked.decoder_model_info
        && got.initial_display_delay_present == asked.initial_display_delay_present
        && got.operating_points == asked.operating_points
        && got.frame_id_numbers_present == asked.frame_id_numbers_present
        && got.enable_order_hint == asked.enable_order_hint
        && got.order_hint_bits_minus_1 == asked.order_hint_bits_minus_1
        && got.film_grain_params_present == asked.film_grain_params_present
        && got.max_frame_width_minus_1 == asked.max_frame_width_minus_1
        && got.max_frame_height_minus_1 == asked.max_frame_height_minus_1
}

/// The temporal units of a stream as they're written, each checked as it's read.
pub struct Units {
    stream: Stream,
    size: (u32, u32),
    limits: Limits,
}

impl Units {
    /// Units of frames of `size`, within `limits`.
    pub fn new(size: [u32; 2], limits: &Limits) -> Self {
        Self {
            stream: Stream::new(),
            size: (size[0], size[1]),
            limits: *limits,
        }
    }

    /// Appends to `out` the temporal unit of one frame the driver encoded, `frame`: a temporal
    /// delimiter, `sequence_header` if the frame starts a segment, then the frame's own OBUs,
    /// less any temporal delimiter the driver wrote. The unit must show one frame of the size
    /// asked for: a key frame if it starts a segment, an inter frame otherwise. On an error
    /// `out` may hold part of the unit.
    pub fn push(
        &mut self,
        sequence_header: &[u8],
        frame: &[u8],
        starts_segment: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        let unreadable = |_| EncodeError::Output("a frame's OBUs can't be read");
        let at = out.len();
        out.extend_from_slice(&TEMPORAL_DELIMITER);
        if starts_segment {
            out.extend_from_slice(sequence_header);
        }
        for obu in obus_within(frame, &self.limits).map_err(unreadable)? {
            let bytes = frame
                .get(obu.offset..obu.payload_offset + obu.payload.len())
                .unwrap_or_default();
            if bytes.first().is_none_or(|b| b & HAS_SIZE == 0) {
                return Err(EncodeError::Output("an OBU without its size"));
            }
            match obu.obu_type {
                kind::TEMPORAL_DELIMITER => {}
                kind::FRAME_HEADER
                | kind::TILE_GROUP
                | kind::FRAME
                | kind::METADATA
                | kind::PADDING => out.extend_from_slice(bytes),
                _ => {
                    return Err(EncodeError::Output(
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
    fn check(&mut self, unit: &[u8], starts_segment: bool) -> Result<(), EncodeError> {
        let frames = self
            .stream
            .temporal_unit(unit, &self.limits)
            .map_err(|_| EncodeError::Output("a frame that doesn't follow from its segment"))?;
        let [frame] = frames.as_slice() else {
            // The reader passes over frames before a key frame, as a decoder starting there would.
            return Err(EncodeError::Output(
                if starts_segment && frames.is_empty() {
                    NO_KEY_FRAME
                } else {
                    "a temporal unit of other than one frame"
                },
            ));
        };
        let shown = frame
            .shown
            .as_ref()
            .filter(|_| frame.decode.is_some())
            .ok_or(EncodeError::Output("a frame that isn't decoded and shown"))?;
        if (shown.width, shown.height) != self.size || shown.render_size != self.size {
            return Err(EncodeError::Output("a frame of another size"));
        }
        match (starts_segment, shown.frame_type) {
            (true, FrameType::Key) | (false, FrameType::Inter) => Ok(()),
            (true, _) => Err(EncodeError::Output(NO_KEY_FRAME)),
            (false, _) => Err(EncodeError::Output("an intra frame inside a segment")),
        }
    }
}
