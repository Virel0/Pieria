//! Transport packets (ITU-T H.222.0, tables 2-2 and 2-6), PES packet headers (table 2-21) and
//! the program association and map sections (tables 2-30 and 2-33), as the writer lays them out.

use pieria_core::Error;

use super::{MUX_DELAY, wrap};
use crate::packet::{PACKET, SYNC};

/// The stream ID of H.264 video's PES packets: the first of the video IDs (table 2-22).
pub(super) const VIDEO_ID: u8 = 0xE0;
/// The stream ID of AAC's and MP3's: the first of the audio IDs.
pub(super) const AUDIO_ID: u8 = 0xC0;
/// The stream ID of AC-3's and E-AC-3's: private stream 1.
pub(super) const PRIVATE_ID: u8 = 0xBD;
/// The most data an audio PES packet's 16-bit length leaves room for after its header.
pub(super) const MAX_AUDIO_PES: usize = 0xFFFF - 8;

/// What the adaptation field of a PES packet's first transport packet says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Start {
    /// Whether the packet is a random access point.
    pub random_access: bool,
    /// The program clock reference's base, on the 90 kHz clock, if the packet carries one.
    pub pcr: Option<u64>,
}

/// The start of a PES packet on `stream_id`: its presentation time, its decode time when that
/// differs, and its length after the length field when it's bounded (audio's), with room for
/// `data` bytes of data. Times are the source's, moved by the muxer's delay.
pub(super) fn pes_header(stream_id: u8, pts: i64, dts: i64, data: Option<usize>) -> Vec<u8> {
    let (pts, dts) = (
        wrap(pts.wrapping_add(MUX_DELAY)),
        wrap(dts.wrapping_add(MUX_DELAY)),
    );
    let with_dts = pts != dts;
    let header: u8 = if with_dts { 10 } else { 5 };
    // The length counts the 3 bytes of flags and header length, the header, and the data.
    let length = data.map_or(0, |n| n.saturating_add(3 + usize::from(header)));
    let length = u16::try_from(length).unwrap_or(0).to_be_bytes();
    let flags: u8 = if with_dts { 0xC0 } else { 0x80 };
    let mut out = vec![
        0, 0, 1, stream_id, length[0], length[1], 0x80, flags, header,
    ];
    if with_dts {
        out.extend_from_slice(&time(0b0011, pts));
        out.extend_from_slice(&time(0b0001, dts));
    } else {
        out.extend_from_slice(&time(0b0010, pts));
    }
    out
}

/// A 33-bit time in the five bytes table 2-21 gives it, with `prefix` in the top four bits and
/// a marker bit after each part.
fn time(prefix: u8, t: u64) -> [u8; 5] {
    let byte = |shift: u32| u8::try_from((t >> shift) & 0xFF).unwrap_or(0);
    [
        (prefix << 4) | ((byte(30) & 0x07) << 1) | 1,
        byte(22),
        (byte(14) & 0xFE) | 1,
        byte(7),
        (byte(0) << 1) | 1,
    ]
}

/// Writes the PES packet `pes` to `out` as transport packets on `pid`, counting them on
/// `counter`. The first carries `start`'s flags; the last is filled out with stuffing in its
/// adaptation field.
pub(super) fn pes(out: &mut Vec<u8>, pid: u16, counter: &mut u8, pes: &[u8], start: Start) {
    let mut rest = pes;
    let mut first = Some(start);
    while !rest.is_empty() {
        let (flags, pcr) = first.map_or((0, None), |s| {
            (if s.random_access { 0x40 } else { 0 }, s.pcr)
        });
        let pcr_flag: u8 = if pcr.is_some() { 0x10 } else { 0 };
        // The adaptation field's length byte, flags and clock reference, when there are any.
        let field = if flags | pcr_flag != 0 {
            2 + if pcr.is_some() { 6 } else { 0 }
        } else {
            0
        };
        let room = PACKET - 4 - field;
        let (payload, after) = rest.split_at(rest.len().min(room));
        let stuffing = room - payload.len();
        header(out, pid, first.is_some(), field + stuffing > 0, counter);
        if field > 0 {
            out.push(u8::try_from(field - 1 + stuffing).unwrap_or(0));
            out.push(flags | pcr_flag);
            if let Some(base) = pcr {
                out.extend_from_slice(&clock_reference(base));
            }
            out.resize(out.len() + stuffing, 0xFF);
        } else if stuffing > 0 {
            // An adaptation field of stuffing alone: its length byte, then if there's room its
            // flags (none set) and stuffing bytes.
            out.push(u8::try_from(stuffing - 1).unwrap_or(0));
            if stuffing > 1 {
                out.push(0);
                out.resize(out.len() + stuffing - 2, 0xFF);
            }
        }
        out.extend_from_slice(payload);
        rest = after;
        first = None;
    }
}

/// A transport packet's four-byte header, with a payload; `adaptation` says whether an
/// adaptation field comes first.
fn header(out: &mut Vec<u8>, pid: u16, unit_start: bool, adaptation: bool, counter: &mut u8) {
    let [hi, lo] = pid.to_be_bytes();
    let control = if adaptation { 0x30 } else { 0x10 };
    out.extend_from_slice(&[SYNC, (u8::from(unit_start) << 6) | (hi & 0x1F), lo]);
    out.push(control | (*counter & 0x0F));
    *counter = counter.wrapping_add(1) & 0x0F;
}

/// A program clock reference: its 33-bit base, six reserved bits set, and an extension of 0.
fn clock_reference(base: u64) -> [u8; 6] {
    let byte = |shift: u32| u8::try_from((base >> shift) & 0xFF).unwrap_or(0);
    [
        byte(25),
        byte(17),
        byte(9),
        byte(1),
        (byte(0) << 7) | 0x7E,
        0,
    ]
}

/// Writes `section` in one transport packet on `pid`: a pointer field of 0 before it, and 0xFF
/// after it to the packet's end.
pub(super) fn section(out: &mut Vec<u8>, pid: u16, counter: &mut u8, section: &[u8]) {
    let end = out.len() + PACKET;
    header(out, pid, true, false, counter);
    out.push(0);
    out.extend_from_slice(section);
    out.resize(end, 0xFF);
}

/// The program association table: transport stream 1, whose program 1 has its map on `map_pid`.
pub(super) fn program_association(map_pid: u16) -> Vec<u8> {
    let [hi, lo] = map_pid.to_be_bytes();
    finish_section(0x00, 1, &[0, 1, 0xE0 | hi, lo])
}

/// The map of program 1: its clock on `clock_pid`, and each stream's type, packet ID and
/// descriptors. Refused if it wouldn't fit in one packet.
pub(super) fn program_map(
    clock_pid: u16,
    streams: &[(u8, u16, Vec<u8>)],
) -> Result<Vec<u8>, Error> {
    let [hi, lo] = clock_pid.to_be_bytes();
    let mut body = vec![0xE0 | hi, lo, 0xF0, 0x00];
    for (stream_type, pid, descriptors) in streams {
        let [hi, lo] = pid.to_be_bytes();
        let [len_hi, len_lo] = u16::try_from(descriptors.len()).unwrap_or(0).to_be_bytes();
        body.extend_from_slice(&[*stream_type, 0xE0 | hi, lo, 0xF0 | len_hi, len_lo]);
        body.extend_from_slice(descriptors);
    }
    let section = finish_section(0x02, 1, &body);
    // The packet's header and pointer field take 5 of its 188 bytes.
    if section.len() > PACKET - 5 {
        return Err(Error::Unsupported {
            at: 0,
            what: "a program map too long for one transport packet",
        });
    }
    Ok(section)
}

/// A long-form section: `table`, its ID field `id`, version 0, current, section 0 of 0, then
/// `body` and the CRC.
fn finish_section(table: u8, id: u16, body: &[u8]) -> Vec<u8> {
    let length = u16::try_from(5 + body.len() + 4).unwrap_or(0);
    let [len_hi, len_lo] = length.to_be_bytes();
    let [id_hi, id_lo] = id.to_be_bytes();
    let mut out = vec![
        table,
        0xB0 | (len_hi & 0x0F),
        len_lo,
        id_hi,
        id_lo,
        0xC1,
        0,
        0,
    ];
    out.extend_from_slice(body);
    let crc = pieria_bits::crc32_mpeg2(&out);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

#[cfg(test)]
mod tests;
