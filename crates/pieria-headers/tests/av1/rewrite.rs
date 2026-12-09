//! Rewrites streams in ways ffmpeg's encoders don't write them, keeping what they code: the
//! length delimited format of annex B.

use pieria_core::Limits;
use pieria_headers::av1::{Obu, kind, obus_within, temporal_units};

fn leb128(mut value: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = u8::try_from(value & 0x7F).unwrap();
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

/// An OBU with a size field, and an extension header if `layer` gives (temporal, spatial) IDs.
fn obu(kind: u8, layer: Option<(u8, u8)>, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![(kind << 3) | 0x02 | if layer.is_some() { 0x04 } else { 0 }];
    if let Some((t, s)) = layer {
        out.push((t << 5) | (s << 3));
    }
    out.extend(leb128(payload.len()));
    out.extend_from_slice(payload);
    out
}

/// The OBU as it was, in the low overhead format.
fn same(o: &Obu<'_>) -> Vec<u8> {
    let layer = o.has_extension.then_some((o.temporal_id, o.spatial_id));
    obu(o.obu_type, layer, o.payload)
}

/// `data` in the length delimited format: each temporal unit's OBUs in frame units, a new one
/// at each frame header, each OBU after its length.
pub fn annex_b(data: &[u8]) -> Vec<u8> {
    let limits = Limits::default();
    let mut out = Vec::new();
    for tu in temporal_units(data, &limits).unwrap() {
        let mut frames: Vec<Vec<u8>> = Vec::new();
        for o in obus_within(tu, &limits).unwrap() {
            let header = matches!(o.obu_type, kind::FRAME | kind::FRAME_HEADER);
            if frames.last().is_none_or(|f| header && has_frame(f)) {
                frames.push(Vec::new());
            }
            let bytes = same(&o);
            let frame = frames.last_mut().unwrap();
            frame.extend(leb128(bytes.len()));
            frame.extend(bytes);
        }
        let mut unit = Vec::new();
        for frame in frames {
            unit.extend(leb128(frame.len()));
            unit.extend(frame);
        }
        out.extend(leb128(unit.len()));
        out.extend(unit);
    }
    out
}

/// Whether a frame unit being built holds a frame header already.
fn has_frame(unit: &[u8]) -> bool {
    let mut at = 0;
    while at < unit.len() {
        let (len, n) = read_leb128(&unit[at..]);
        let kind = (unit[at + n] >> 3) & 0x0F;
        if matches!(kind, kind::FRAME | kind::FRAME_HEADER) {
            return true;
        }
        at += n + len;
    }
    false
}

fn read_leb128(data: &[u8]) -> (usize, usize) {
    let mut value = 0;
    for (i, b) in data.iter().enumerate() {
        value |= usize::from(b & 0x7F) << (7 * i);
        if b & 0x80 == 0 {
            return (value, i + 1);
        }
    }
    panic!("a leb128 without its end");
}
