//! Rewrites streams in ways ffmpeg's encoders don't write them, keeping what they code: the
//! length delimited format of annex B, frame OBUs split into a frame header, a redundant copy and
//! a tile group per tile, and OBU extension headers with a layer to drop.

use pieria_core::Limits;
use pieria_headers::av1::{Obu, Stream, kind, obus_within, temporal_units};

/// Bits, most significant first.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: usize,
}

impl Bits {
    fn put(&mut self, value: u64, width: u32) {
        for i in (0..width).rev() {
            if self.used.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if (value >> i) & 1 == 1 {
                *self.bytes.last_mut().unwrap() |= 0x80 >> (self.used % 8);
            }
            self.used += 1;
        }
    }

    /// The first `n` bits of `data`.
    fn copy(&mut self, data: &[u8], n: u64) {
        for i in 0..n {
            let bit = (data[usize::try_from(i / 8).unwrap()] >> (7 - i % 8)) & 1;
            self.put(u64::from(bit), 1);
        }
    }

    fn align(&mut self) {
        self.used = self.bytes.len() * 8;
    }
}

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

/// `data` with each frame OBU split into a frame header OBU, a redundant copy, and a tile group
/// OBU for each tile, with `tile_start_and_end_present_flag` set when there is more than one.
pub fn split_frames(data: &[u8]) -> Vec<u8> {
    let limits = Limits::default();
    let mut stream = Stream::new();
    let mut out = Vec::new();
    for tu in temporal_units(data, &limits).unwrap() {
        let frames = stream.temporal_unit(tu, &limits).unwrap();
        let mut frames = frames.iter();
        for o in obus_within(tu, &limits).unwrap() {
            if !matches!(o.obu_type, kind::FRAME | kind::FRAME_HEADER) {
                out.extend(same(&o));
                continue;
            }
            let f = frames.next().unwrap();
            if o.obu_type == kind::FRAME_HEADER {
                out.extend(same(&o));
                continue;
            }
            let h = &f.header;
            let mut header = Bits::default();
            header.copy(o.payload, h.header_bits);
            header.put(1, 1);
            out.extend(obu(kind::FRAME_HEADER, None, &header.bytes));
            out.extend(obu(kind::REDUNDANT_FRAME_HEADER, None, &header.bytes));
            let t = &h.tile_info;
            let bits = u32::from(t.tile_cols_log2) + u32::from(t.tile_rows_log2);
            for (n, tile) in (0u64..).zip(&f.tiles) {
                let mut group = Bits::default();
                if t.num_tiles() > 1 {
                    group.put(1, 1);
                    group.put(n, bits);
                    group.put(n, bits);
                    group.align();
                }
                group
                    .bytes
                    .extend_from_slice(&tu[tile.offset..tile.offset + tile.size]);
                out.extend(obu(kind::TILE_GROUP, None, &group.bytes));
            }
        }
    }
    out
}

/// `data` with `operating_point_idc` of its sequence headers' first operating point set to
/// `idc` (its 12 bits start 12 bits into the payload of a header without timing information),
/// every frame and tile group OBU given an extension header for temporal and spatial layer 0,
/// and a copy in temporal layer 1 after each.
pub fn layers(data: &[u8], idc: u16) -> Vec<u8> {
    let limits = Limits::default();
    let mut out = Vec::new();
    for o in obus_within(data, &limits).unwrap() {
        match o.obu_type {
            kind::SEQUENCE_HEADER => {
                let mut payload = o.payload.to_vec();
                for i in 0..12 {
                    let bit = 12 + i;
                    let mask = 0x80 >> (bit % 8);
                    if (idc >> (11 - i)) & 1 == 1 {
                        payload[bit / 8] |= mask;
                    } else {
                        payload[bit / 8] &= !mask;
                    }
                }
                out.extend(obu(o.obu_type, None, &payload));
            }
            kind::FRAME | kind::FRAME_HEADER | kind::TILE_GROUP => {
                out.extend(obu(o.obu_type, Some((0, 0)), o.payload));
                out.extend(obu(o.obu_type, Some((1, 0)), o.payload));
            }
            _ => out.extend(same(&o)),
        }
    }
    out
}
