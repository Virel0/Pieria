//! Which frames of a VC-1 stream nothing after them is decoded from.

use pieria_core::Limits;
use pieria_headers::nal;
use pieria_headers::vc1::{self, Coding, PictureType, Sequence, StructC};

use super::engines::units;
use crate::stills::reading::Opened;

/// The most bytes of a picture's start that say whether it is a B picture, some to spare.
const START: usize = 16;

/// A VC-1 stream's headers, read as its frames go by in decoding order.
#[derive(Default)]
pub(super) struct Vc1 {
    sequence: Option<Sequence>,
    /// How the pictures are coded, once a header has said.
    coding: Option<Coding>,
}

impl Vc1 {
    /// The start of `opened`'s stream, after what its container says of it.
    pub(super) fn new(opened: &Opened) -> Self {
        let mut stream = Self::default();
        for unit in opened.elementary.iter().flat_map(|e| e.config()) {
            stream.header(unit);
        }
        stream
    }

    /// Takes in `unit` if it is one of the stream's headers, and says whether it is.
    fn header(&mut self, unit: &[u8]) -> bool {
        if self.coding.is_none()
            && let Ok(layer) = vc1::parse_sequence_layer(unit)
            && let StructC::SimpleMain(m) = layer.struct_c
        {
            self.coding = Some(Coding::simple_main(&m, layer.width, layer.height));
            return true;
        }
        match unit.split_first() {
            Some((&vc1::SEQUENCE_HEADER, body)) => {
                self.sequence = vc1::parse_sequence_header(&nal::rbsp(body)).ok();
                self.coding = None;
                true
            }
            Some((&vc1::ENTRY_POINT, body)) => {
                self.coding = self.sequence.as_ref().and_then(|s| {
                    let entry = vc1::parse_entry_point(&nal::rbsp(body), s).ok()?;
                    Some(Coding::advanced(s, &entry))
                });
                true
            }
            _ => false,
        }
    }

    /// Whether nothing is decoded from frame `data`, the next in decoding order: a B picture's (SMPTE ST
    /// 421:2013, clause 5.4), or in the Advanced profile a BI picture's or a pair of such fields.
    /// In the Simple and Main profiles a BI picture sets the rounding of those after it (clause
    /// 8.3.7), and where pictures may be range reduced a B picture may bring the anchor it shares
    /// with the next to its own range (8.3.4.11): those are never left out.
    pub(super) fn unreferenced(&mut self, opened: &Opened, data: &[u8], limits: &Limits) -> bool {
        if let Some(c) = self.coding.filter(|c| c.profile != vc1::Profile::Advanced) {
            let header = vc1::parse_picture(data, &c, limits);
            return !c.range_reduction && header.is_ok_and(|h| h.kind == PictureType::B);
        }
        let (mut frames, mut all) = (0, true);
        for unit in units(opened, data) {
            if self.header(unit) {
                all = false;
            } else if let Some((&vc1::FRAME, body)) = unit.split_first() {
                let start = nal::rbsp(body.get(..START).unwrap_or(body));
                let early = |c: &Coding| vc1::is_shown_early(&start, c).unwrap_or(false);
                all &= self.coding.as_ref().is_some_and(early);
                frames += 1;
            }
        }
        all && frames > 0
    }
}
