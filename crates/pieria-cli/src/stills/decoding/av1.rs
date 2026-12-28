//! Which temporal units of an AV1 stream nothing after them is decoded from.

use pieria_core::Limits;
use pieria_headers::av1::Stream;

use crate::stills::reading::Opened;

/// An AV1 stream's headers, read as its temporal units go by in decoding order.
pub(super) struct Av1 {
    stream: Stream,
}

impl Av1 {
    /// The start of `opened`'s stream, after what its container says of it.
    pub(super) fn new(opened: &Opened, limits: &Limits) -> Self {
        let mut stream = Stream::new();
        for unit in opened.elementary.iter().flat_map(|e| e.config()) {
            // One that doesn't read is left to the decoder; the units then don't read here either,
            // unless they carry a sequence header of their own.
            let _ = stream.temporal_unit(unit, limits);
        }
        Self { stream }
    }

    /// Whether nothing is decoded from temporal unit `data`, the next in decoding order: it holds
    /// one frame, shown, which is stored in no reference slot (`refresh_frame_flags` 0, AV1
    /// 5.9.2 and 7.20), and neither a new sequence header nor frame ids, which count on from one
    /// frame to the next (6.8.2). None where it doesn't read, after which nothing is known of the
    /// units that follow.
    pub(super) fn unreferenced(&mut self, data: &[u8], limits: &Limits) -> Option<bool> {
        let before = self.stream.sequence().cloned();
        let frames = self.stream.temporal_unit(data, limits).ok()?;
        let sequence = self.stream.sequence()?;
        let [frame] = frames.as_slice() else {
            return Some(false);
        };
        let header = &frame.header;
        Some(
            header.show_frame
                && !header.show_existing_frame
                && header.refresh_frame_flags == 0
                && !sequence.frame_id_numbers_present
                && before.as_ref() == Some(sequence),
        )
    }
}
