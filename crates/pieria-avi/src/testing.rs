//! Building AVI files by hand for tests.

/// A chunk of `id` around `body`, padded to an even length.
pub(crate) fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// A list of `kind` holding `items`.
pub(crate) fn list(id: &[u8; 4], kind: &[u8; 4], items: &[Vec<u8>]) -> Vec<u8> {
    let mut body = kind.to_vec();
    for item in items {
        body.extend_from_slice(item);
    }
    chunk(id, &body)
}

/// The concatenation of little-endian 32-bit words.
pub(crate) fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A main header for `streams` streams of 64 by 48 pixels.
pub(crate) fn avih(streams: u32) -> Vec<u8> {
    chunk(
        b"avih",
        &words(&[40_000, 0, 0, 0x10, 25, 0, streams, 0, 64, 48, 0, 0, 0, 0]),
    )
}

/// A stream header of `kind`, ticking `scale / rate`, `length` ticks long, with samples of
/// `sample_size` bytes.
pub(crate) fn strh(
    kind: &[u8; 4],
    scale: u32,
    rate: u32,
    length: u32,
    sample_size: u32,
) -> Vec<u8> {
    let mut body = kind.to_vec();
    body.extend_from_slice(b"\0\0\0\0");
    body.extend_from_slice(&words(&[
        0,
        0,
        0,
        scale,
        rate,
        0,
        length,
        0,
        u32::MAX,
        sample_size,
    ]));
    body.extend_from_slice(&[0; 8]);
    chunk(b"strh", &body)
}

/// A `BITMAPINFOHEADER` of `code`, then `extra`.
pub(crate) fn bitmap(code: &[u8; 4], width: u32, height: u32, extra: &[u8]) -> Vec<u8> {
    let mut body = words(&[40, width, height]);
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&24u16.to_le_bytes());
    body.extend_from_slice(code);
    body.extend_from_slice(&words(&[0, 0, 0, 0, 0]));
    body.extend_from_slice(extra);
    chunk(b"strf", &body)
}

/// A `WAVEFORMATEX` of `tag`, then `extra`.
pub(crate) fn wave(
    tag: u16,
    channels: u16,
    rate: u32,
    align: u16,
    bits: u16,
    extra: &[u8],
) -> Vec<u8> {
    let mut body = tag.to_le_bytes().to_vec();
    body.extend_from_slice(&channels.to_le_bytes());
    body.extend_from_slice(&words(&[rate, rate * u32::from(align)]));
    body.extend_from_slice(&align.to_le_bytes());
    body.extend_from_slice(&bits.to_le_bytes());
    body.extend_from_slice(&(extra.len() as u16).to_le_bytes());
    body.extend_from_slice(extra);
    chunk(b"strf", &body)
}

/// A video stream list of `code`, 25 frames a second, `length` frames, with `more` after.
pub(crate) fn video(code: &[u8; 4], length: u32, more: &[Vec<u8>]) -> Vec<u8> {
    let mut items = vec![strh(b"vids", 1, 25, length, 0), bitmap(code, 64, 48, &[])];
    items.extend_from_slice(more);
    list(b"LIST", b"strl", &items)
}

/// A PCM stream list: 16-bit mono at 8 kHz, counted in 2-byte samples.
pub(crate) fn pcm(length: u32) -> Vec<u8> {
    list(
        b"LIST",
        b"strl",
        &[
            strh(b"auds", 1, 8000, length, 2),
            wave(1, 1, 8000, 2, 16, &[]),
        ],
    )
}

/// An AVI file: a header list holding `streams`, a `movi` list holding `data`, then `after`.
pub(crate) fn file(streams: &[Vec<u8>], data: &[Vec<u8>], after: &[Vec<u8>]) -> Vec<u8> {
    let mut hdrl = vec![avih(streams.len() as u32)];
    hdrl.extend_from_slice(streams);
    let mut items = vec![list(b"LIST", b"hdrl", &hdrl), list(b"LIST", b"movi", data)];
    items.extend_from_slice(after);
    list(b"RIFF", b"AVI ", &items)
}

/// An `idx1` chunk of `(code, flags, offset, size)` entries.
pub(crate) fn idx1(entries: &[(&[u8; 4], u32, u32, u32)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (code, flags, offset, size) in entries {
        body.extend_from_slice(*code);
        body.extend_from_slice(&words(&[*flags, *offset, *size]));
    }
    chunk(b"idx1", &body)
}

/// Where `needle` first starts in `haystack`.
pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap()
}
