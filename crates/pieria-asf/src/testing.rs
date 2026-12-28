//! ASF files made in memory for this crate's tests, laid out as ffmpeg lays out its own.

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use crate::object::{AUDIO, DATA, FILE, HEADER, Id, STREAM, VIDEO, WITH_AUDIO, WITH_VIDEO};

/// The packet size of [`File`]'s files.
pub(crate) const PACKET: usize = 100;

/// The preroll of its files, in milliseconds.
pub(crate) const PREROLL: u32 = 3100;

/// An object of `content`.
pub(crate) fn object(id: Id, content: &[u8]) -> Vec<u8> {
    let size = 24 + content.len() as u64;
    [&id[..], &size.to_le_bytes(), content].concat()
}

/// `text` in UTF-16 with a zero after it.
pub(crate) fn utf16(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

/// The file's own object: it plays for `ms`, its size is `size` and its flags `flags`.
pub(crate) fn times(size: u64, ms: u64, flags: u32, packet: (u32, u32)) -> Vec<u8> {
    let mut b = vec![0; 16];
    b.extend(size.to_le_bytes());
    b.extend([0; 16]);
    b.extend(((ms + u64::from(PREROLL)) * 10_000).to_le_bytes());
    b.extend([0; 8]);
    b.extend(u64::from(PREROLL).to_le_bytes());
    for n in [flags, packet.0, packet.1, 0] {
        b.extend(n.to_le_bytes());
    }
    object(FILE, &b)
}

/// A stream's object from its two identifiers, setup data, data after that, and number.
pub(crate) fn stream(ids: (Id, Id), setup: &[u8], after: &[u8], number: u16) -> Vec<u8> {
    let mut b = [ids.0, ids.1].concat();
    b.extend([0; 8]);
    b.extend((setup.len() as u32).to_le_bytes());
    b.extend((after.len() as u32).to_le_bytes());
    b.extend(number.to_le_bytes());
    b.extend([0; 4]);
    b.extend([setup, after].concat());
    object(STREAM, &b)
}

/// A video stream of 64 by 48 of the codec `code`, with `extra` as its setup data.
pub(crate) fn video(number: u16, code: [u8; 4], extra: &[u8]) -> Vec<u8> {
    let size = 40 + extra.len();
    let mut b = Vec::new();
    b.extend(64u32.to_le_bytes());
    b.extend(48u32.to_le_bytes());
    b.push(2);
    b.extend((size as u16).to_le_bytes());
    b.extend((size as u32).to_le_bytes());
    b.extend(64i32.to_le_bytes());
    b.extend(48i32.to_le_bytes());
    b.extend([1, 0, 24, 0]);
    b.extend(code);
    b.extend([0; 20]);
    b.extend(extra);
    stream((VIDEO, WITH_VIDEO), &b, &[], number)
}

/// The bytes after an audio stream's setup data, its frames spread over `spread`.
pub(crate) fn after(spread: u8) -> [u8; 8] {
    [spread, 1, 0, 1, 0, 1, 0, 0]
}

/// The setup data of 8 kHz mono audio of the format `tag`.
pub(crate) fn wave(tag: u16) -> Vec<u8> {
    let mut b = tag.to_le_bytes().to_vec();
    b.extend([1, 0, 0x40, 0x1F, 0, 0, 0x80, 0x3E, 0, 0, 2, 0, 16, 0, 0, 0]);
    b
}

/// An audio stream of 16-bit PCM.
pub(crate) fn audio(number: u16) -> Vec<u8> {
    stream((AUDIO, WITH_AUDIO), &wave(1), &after(1), number)
}

/// A payload: a stream's number and keyframe bit, its frame's number, where in the frame it goes,
/// the frame's size, its time from the file's start, and the data.
pub(crate) type Payload<'a> = (u8, u8, u32, u32, u32, &'a [u8]);

/// A data packet of `payloads`, which it counts.
pub(crate) fn packet(payloads: &[Payload<'_>]) -> Vec<u8> {
    let mut b = Vec::new();
    for &(stream, frame, offset, size, time, data) in payloads {
        b.extend([stream, frame]);
        b.extend(offset.to_le_bytes());
        b.push(8);
        b.extend(size.to_le_bytes());
        b.extend((time + PREROLL).to_le_bytes());
        b.extend((data.len() as u16).to_le_bytes());
        b.extend(data);
    }
    let unused = PACKET - 13 - b.len();
    let mut p = vec![0x82, 0, 0, 0x09, 0x5D, u8::try_from(unused).unwrap()];
    p.extend([0; 6]);
    p.push(0x80 | payloads.len() as u8);
    p.extend(b);
    p.resize(PACKET, 0);
    p
}

/// A header of `objects`.
pub(crate) fn header(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut b = (objects.len() as u32).to_le_bytes().to_vec();
    b.extend([1, 2]);
    b.extend(objects.concat());
    object(HEADER, &b)
}

/// The data object of `packets`.
pub(crate) fn data(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0; 16];
    b.extend((packets.len() as u64).to_le_bytes());
    b.extend([1, 1]);
    b.extend(packets.concat());
    object(DATA, &b)
}

/// A file that plays for a second, of the streams `streams` and the packets `packets`.
pub(crate) fn file(streams: &[Vec<u8>], packets: &[Vec<u8>]) -> Vec<u8> {
    let size = PACKET as u32;
    let mut objects = vec![times(0, 1000, 2, (size, size))];
    objects.extend_from_slice(streams);
    [header(&objects), data(packets)].concat()
}
