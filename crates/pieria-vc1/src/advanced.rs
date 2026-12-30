//! An Advanced profile frame: its picture header, its slices (clause 7.1.2), and for a frame
//! coded as two fields each field's.

use pieria_core::Error;
use pieria_headers::vc1::{self, Coding, PictureType};

use crate::decoder::{Decoder, Sink};
use crate::drive::Slice;
use crate::output::Meta;

/// Decodes the frame whose BDUs are `units` (each its start code suffix and its payload,
/// emulation prevention taken out), the frame's own first.
pub(crate) fn frame(
    decoder: &mut Decoder,
    units: &[(u8, Vec<u8>)],
    coding: &Coding,
    range_map: [Option<u8>; 2],
    tag: Option<u64>,
    out: &mut Sink<'_>,
) -> Result<(), Error> {
    let Some((_, first)) = units.first() else {
        return Ok(());
    };
    let header = match vc1::parse_picture(first, coding, decoder.limits()) {
        Ok(h) => h,
        Err(e @ Error::TooLarge { .. }) => return Err(e),
        Err(_) => {
            decoder.count_dropped();
            return Ok(());
        }
    };
    let rows = coding.macroblocks().1 as usize;
    let mut slices = vec![Slice {
        data: first,
        bit: header.header_bits as usize,
        rows: (0, rows),
    }];
    for (suffix, data) in units.iter().skip(1) {
        if *suffix != vc1::SLICE {
            continue;
        }
        let after = slices.last().map_or(0, |s| s.rows.0) as u16;
        // A slice that doesn't read leaves its rows to concealment.
        let Ok(slice) = vc1::parse_slice(data, coding, after, decoder.limits()) else {
            continue;
        };
        let start = usize::from(slice.address);
        if let Some(last) = slices.last_mut() {
            last.rows.1 = start;
        }
        slices.push(Slice {
            data,
            bit: slice.header_bits as usize,
            rows: (start, rows),
        });
    }
    let meta = Meta {
        kind: header.kind,
        coding: header.fcm,
        size: coding.size,
        top_field_first: header.tff,
        tag,
        range_map,
        ..Meta::default()
    };
    if header.kind == PictureType::Skipped {
        return decoder.picture(coding, &header, &[], meta, out);
    }
    decoder.picture(coding, &header, &slices, meta, out)
}
