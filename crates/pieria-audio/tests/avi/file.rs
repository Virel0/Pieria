//! Makes AVI files of one audio stream, its chunks and header fields as a test asks.

/// The audio stream's header fields.
#[derive(Debug, Clone, Copy)]
pub struct Header<'a> {
    /// `WAVEFORMATEX`: the format tag, channels, sample rate, block size and bits a sample.
    pub tag: u16,
    pub channels: u16,
    pub rate: u32,
    pub block: u16,
    pub bits: u16,
    /// The bytes after it.
    pub extra: &'a [u8],
    /// The stream header's `dwScale`, `dwRate`, `dwStart` and `dwSampleSize`.
    pub tick: (u32, u32),
    pub start: u32,
    pub size: u32,
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out.resize(out.len().next_multiple_of(2), 0);
    out
}

fn list(id: &[u8; 4], kind: &[u8; 4], items: &[Vec<u8>]) -> Vec<u8> {
    chunk(id, &[kind.to_vec(), items.concat()].concat())
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The extra bytes of `WAVEFORMATEXTENSIBLE`: all of a sample's `bits` valid, the speakers `mask`
/// says, and the sub-format of tag `tag`.
pub fn extensible(tag: u16, bits: u16, mask: u32) -> Vec<u8> {
    let mut out = bits.to_le_bytes().to_vec();
    out.extend(mask.to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend([0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    out
}

/// A file of the stream `h` describes, a data chunk for each of `chunks`, with an `idx1`.
pub fn avi(h: &Header<'_>, chunks: &[&[u8]]) -> Vec<u8> {
    made(h, chunks, false)
}

/// [`avi`], with a picture of 25 a second stored before each chunk.
pub fn avi_beside_pictures(h: &Header<'_>, chunks: &[&[u8]]) -> Vec<u8> {
    made(h, chunks, true)
}

/// The header list of a video stream of `count` pictures, 25 a second.
fn video(count: u32) -> Vec<u8> {
    let mut strh = b"vidsMJPG".to_vec();
    strh.extend(words(&[0, 0, 0, 1, 25, 0, count, 0, !0, 0, 0, 0]));
    let mut strf = words(&[40, 16, 16, 24 << 16 | 1]);
    strf.extend(b"MJPG");
    strf.extend(words(&[0, 0, 0, 0, 0]));
    let items = [chunk(b"strh", &strh), chunk(b"strf", &strf)];
    list(b"LIST", b"strl", &items)
}

fn made(h: &Header<'_>, chunks: &[&[u8]], pictures: bool) -> Vec<u8> {
    let bytes: usize = chunks.iter().map(|c| c.len()).sum();
    let length = match h.size {
        0 => chunks.len() as u32,
        size => bytes as u32 / size,
    };
    let mut strh = b"auds\0\0\0\0".to_vec();
    let (scale, rate) = h.tick;
    strh.extend(words(&[
        0, 0, 0, scale, rate, h.start, length, 0, !0, h.size, 0, 0,
    ]));
    let mut strf = [h.tag, h.channels].map(u16::to_le_bytes).concat();
    strf.extend(words(&[h.rate, h.rate * u32::from(h.block)]));
    strf.extend(
        [h.block, h.bits, h.extra.len() as u16]
            .map(u16::to_le_bytes)
            .concat(),
    );
    strf.extend(h.extra);
    let stream = list(
        b"LIST",
        b"strl",
        &[chunk(b"strh", &strh), chunk(b"strf", &strf)],
    );
    let count = 1 + u32::from(pictures);
    let main = chunk(
        b"avih",
        &words(&[0, 0, 0, 0x10, 0, 0, count, 0, 0, 0, 0, 0, 0, 0]),
    );
    let (mut data, mut index, mut at) = (Vec::new(), Vec::new(), 4);
    let mut store = |id: &[u8; 4], body: &[u8]| {
        let stored = chunk(id, body);
        index.extend(id);
        index.extend(words(&[0x10, at, body.len() as u32]));
        at += stored.len() as u32;
        data.push(stored);
    };
    for c in chunks {
        if pictures {
            store(b"00dc", &[0xFF, 0xD8, 0xFF, 0xD9]);
        }
        store(if pictures { b"01wb" } else { b"00wb" }, c);
    }
    let mut header = vec![main];
    header.extend(pictures.then(|| video(chunks.len() as u32)));
    header.push(stream);
    let items = [
        list(b"LIST", b"hdrl", &header),
        list(b"LIST", b"movi", &data),
        chunk(b"idx1", &index),
    ];
    list(b"RIFF", b"AVI ", &items)
}
