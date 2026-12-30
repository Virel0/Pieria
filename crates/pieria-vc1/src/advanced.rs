//! An Advanced profile frame: its picture header, its slices (clause 7.1.2), and for a frame
//! coded as two fields each field's.

use pieria_core::Error;
use pieria_headers::vc1::{self, Coding, PictureType};

use crate::decoder::{Decoder, Sink};
use crate::order::Part;
use crate::output::Meta;

/// Decodes the frame whose BDUs are `units` (each its start code suffix and its payload,
/// emulation prevention taken out), the frame's own first.
pub(crate) fn frame(
    decoder: &mut Decoder,
    units: Vec<(u8, Vec<u8>)>,
    coding: &Coding,
    meta: Meta,
    out: &mut Sink<'_>,
) -> Result<(), Error> {
    let Some((_, first)) = units.first() else {
        return Ok(());
    };
    // `FCM` 11b: two field pictures.
    if coding.interlace && first.first().is_some_and(|b| b >> 6 == 3) {
        return decoder.field_frame(coding, units, meta, out);
    }
    let header = match vc1::parse_picture(first, coding, decoder.limits()) {
        Ok(h) => h,
        Err(e @ (Error::TooLarge { .. } | Error::Unsupported { .. })) => return Err(e),
        Err(_) => {
            decoder.count_dropped();
            return Ok(());
        }
    };
    let rows = coding.macroblocks().1 as usize;
    let mut parts = vec![Part {
        unit: 0,
        bit: header.header_bits as usize,
        rows: (0, rows),
    }];
    for (unit, (suffix, data)) in units.iter().enumerate().skip(1) {
        if *suffix != vc1::SLICE {
            continue;
        }
        let after = parts.last().map_or(0, |s| s.rows.0) as u16;
        // A slice that doesn't read leaves its rows to concealment.
        let Ok(slice) = vc1::parse_slice(data, coding, after, decoder.limits()) else {
            continue;
        };
        let start = usize::from(slice.address);
        if let Some(last) = parts.last_mut() {
            last.rows.1 = start;
        }
        parts.push(Part {
            unit,
            bit: slice.header_bits as usize,
            rows: (start, rows),
        });
    }
    let meta = Meta {
        kind: header.kind,
        coding: header.fcm,
        top_field_first: header.tff,
        ..meta
    };
    let data: Vec<Vec<u8>> = units.into_iter().map(|(_, data)| data).collect();
    if header.kind == PictureType::Skipped {
        parts.clear();
    }
    decoder.picture(coding, header, (data, parts), meta, out)
}
