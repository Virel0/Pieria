//! Building transport packets, sections and PES headers by hand for tests, field by field as
//! H.222.0's tables lay them out.

use crate::packet::PACKET;

/// A 188-byte packet on `pid`: a payload-only one, or with an adaptation field whose random
/// access flag is set when `random_access` is; padded with 0xFF stuffing in the adaptation field.
pub(crate) fn packet(pid: u16, unit_start: bool, random_access: bool, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![
        0x47,
        (u8::from(unit_start) << 6) | (pid >> 8) as u8,
        pid as u8,
    ];
    let room = PACKET - 4 - payload.len();
    if room == 0 && !random_access {
        out.push(0x10);
    } else {
        out.push(0x30);
        let length = room - 1;
        out.push(length as u8);
        if length > 0 {
            out.push(if random_access { 0x40 } else { 0x00 });
            out.extend(std::iter::repeat_n(0xFF, length - 1));
        }
    }
    out.extend_from_slice(payload);
    out
}

/// A PSI section with `table_id` and `body` after its 8-byte header, its CRC appended.
pub(crate) fn section(table_id: u8, id: u16, body: &[u8]) -> Vec<u8> {
    let length = (5 + body.len() + 4) as u16;
    let mut out = vec![table_id, 0xB0 | (length >> 8) as u8, length as u8];
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0xC1, 0x00, 0x00]);
    out.extend_from_slice(body);
    let crc = pieria_bits::crc32_mpeg2(&out);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

/// A program association table listing `(program number, map PID)` pairs.
pub(crate) fn pat(programs: &[(u16, u16)]) -> Vec<u8> {
    let body: Vec<u8> = programs
        .iter()
        .flat_map(|&(n, pid)| [(n >> 8) as u8, n as u8, 0xE0 | (pid >> 8) as u8, pid as u8])
        .collect();
    section(0x00, 1, &body)
}

/// A program map with clock PID `pcr` and `(stream type, PID, descriptors)` streams.
pub(crate) fn pmt(number: u16, pcr: u16, streams: &[(u8, u16, Vec<u8>)]) -> Vec<u8> {
    let mut body = vec![0xE0 | (pcr >> 8) as u8, pcr as u8, 0xF0, 0x00];
    for (kind, pid, info) in streams {
        body.extend_from_slice(&[*kind, 0xE0 | (pid >> 8) as u8, *pid as u8]);
        body.extend_from_slice(&[0xF0 | (info.len() >> 8) as u8, info.len() as u8]);
        body.extend_from_slice(info);
    }
    section(0x02, number, &body)
}

/// A section as the payload of the packet that starts it: a pointer field of zero first.
pub(crate) fn psi_payload(section: &[u8]) -> Vec<u8> {
    [&[0][..], section].concat()
}

/// A 33-bit time in the five bytes table 2-21 lays out, with `prefix` in the top four bits.
pub(crate) fn time_field(prefix: u8, t: u64) -> [u8; 5] {
    [
        (prefix << 4) | (((t >> 30) as u8 & 0x07) << 1) | 1,
        (t >> 22) as u8,
        (((t >> 15) as u8 & 0x7F) << 1) | 1,
        (t >> 7) as u8,
        ((t as u8 & 0x7F) << 1) | 1,
    ]
}

/// The start of a video PES packet with a presentation time and, if given, a decode time.
pub(crate) fn pes_start(pts: u64, dts: Option<u64>) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0xE0, 0, 0, 0x80];
    match dts {
        Some(dts) => {
            out.extend_from_slice(&[0xC0, 10]);
            out.extend_from_slice(&time_field(0b0011, pts));
            out.extend_from_slice(&time_field(0b0001, dts));
        }
        None => {
            out.extend_from_slice(&[0x80, 5]);
            out.extend_from_slice(&time_field(0b0010, pts));
        }
    }
    out
}
