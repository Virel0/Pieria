use super::*;
use crate::report::Details;

#[test]
fn tells_files_by_their_first_bytes() {
    assert_eq!(RawFile::of(b"fLaC\0\0\0\x22"), Some(RawFile::Flac));
    assert_eq!(RawFile::of(b"RIFF"), Some(RawFile::Pcm));
    assert_eq!(RawFile::of(b"FORM"), Some(RawFile::Pcm));
    assert_eq!(RawFile::of(b"wvpk"), Some(RawFile::WavPack));
    assert_eq!(RawFile::of(b"MAC \x96\x0F"), Some(RawFile::Ape));
    assert_eq!(RawFile::of(b"MACF\x96\x0F"), Some(RawFile::Ape));
    assert_eq!(RawFile::of(b"MAC address"), None);
    assert_eq!(RawFile::of(b"MPCKSH"), Some(RawFile::Musepack));
    assert_eq!(RawFile::of(b"MP+\x17"), Some(RawFile::Musepack));
    assert_eq!(RawFile::of(b"MP+\x05"), None);
    assert_eq!(RawFile::of(&[0x0B, 0x77, 0x12, 0x34]), Some(RawFile::Ac3));
    assert_eq!(RawFile::of(&[0x7F, 0xFE, 0x80, 0x01]), Some(RawFile::Dts));
    assert_eq!(RawFile::of(&[0x64, 0x58, 0x20, 0x25]), Some(RawFile::Dts));
    assert_eq!(RawFile::of(&[0xFF, 0xF1, 0x50, 0x80]), Some(RawFile::Adts));
    assert_eq!(RawFile::of(&[0xFF, 0xFB, 0x90, 0x00]), Some(RawFile::Mp3));
    assert_eq!(
        RawFile::of(&[0, 0, 0, 0, 0xF8, 0x72, 0x6F, 0xBA]),
        Some(RawFile::TrueHd)
    );
    // Matroska, a transport stream, an MP4 box, MLP's major sync and too little to tell.
    assert_eq!(RawFile::of(&[0x1A, 0x45, 0xDF, 0xA3]), None);
    assert_eq!(RawFile::of(&[0x47, 0x40, 0x00, 0x10]), None);
    assert_eq!(RawFile::of(b"\0\0\0\x20ftyp"), None);
    assert_eq!(RawFile::of(&[0, 0, 0, 0, 0xF8, 0x72, 0x6F, 0xBB]), None);
    assert_eq!(RawFile::of(&[0x0B]), None);
}

#[test]
fn looks_past_an_id3_tag() {
    // A tag of 5 bytes after its header, then FLAC's marker, or an MP3 frame.
    let tag = b"ID3\x04\x00\x00\x00\x00\x00\x05TIT2x";
    let flac = [&tag[..], b"fLaC"].concat();
    let mp3 = [&tag[..], &[0xFF, 0xFB, 0x90, 0x00]].concat();
    assert_eq!(RawFile::sniff(flac.as_slice()), Ok(Some(RawFile::Flac)));
    assert_eq!(RawFile::sniff(mp3.as_slice()), Ok(Some(RawFile::Mp3)));
    // Zeros between belong to no format; Monkey's Audio files are read past them.
    let zeros = |file: &[u8]| [&tag[..], &[0; 500], file].concat();
    let ape = zeros(b"MAC \x96\x0F");
    assert_eq!(RawFile::sniff(ape.as_slice()), Ok(Some(RawFile::Ape)));
    let flac = zeros(b"fLaC");
    assert_eq!(RawFile::sniff(flac.as_slice()), Ok(None));
    assert_eq!(RawFile::sniff(&tag[..4]), Ok(None));
    assert_eq!(id3_end(tag), Some(15));
    // Sizes are seven bits a byte; a footer adds 10.
    assert_eq!(id3_end(b"ID3\x04\x00\x00\x00\x00\x01\x00"), Some(10 + 128));
    assert_eq!(id3_end(b"ID3\x04\x00\x10\x00\x00\x00\x05"), Some(25));
    assert_eq!(id3_end(b"ID3\x04\x00"), None);
}

/// An ADTS frame of `len` bytes: AAC LC, 48 kHz, stereo, one raw data block, the rest zeros.
fn adts(len: usize) -> Vec<u8> {
    adts_blocks(len, 1)
}

/// An ADTS frame of `len` bytes holding `blocks` raw data blocks.
fn adts_blocks(len: usize, blocks: u8) -> Vec<u8> {
    let mut f = vec![0u8; len];
    let n = len as u32;
    f[..7].copy_from_slice(&[
        0xFF,
        0xF1,
        0x4C,
        0x80 | (n >> 11) as u8,
        (n >> 3) as u8,
        ((n & 7) << 5) as u8 | 0x1F,
        0xFC | (blocks - 1),
    ]);
    f
}

#[test]
fn adts_frames_are_counted_whatever_their_sizes_and_past_damage() {
    let mut data = Vec::new();
    for len in [200, 300, 250] {
        data.extend(adts(len));
    }
    // Bytes where no frame starts, then two more frames, then one cut short.
    data.extend([0x12, 0x34, 0xFF, 0x00]);
    data.extend(adts(180));
    data.extend(adts(220));
    data.extend(&adts(300)[..100]);
    let r = crate::probe(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(r.container, Container::Adts);
    assert_eq!(r.streams[0].codec, Codec::Aac);
    // Five whole frames of 1024 samples at 48 kHz.
    assert_eq!(r.duration_ns, Some(5 * 1024 * 1_000_000_000 / 48_000));
}

#[test]
fn lengths_in_samples_become_nanoseconds() {
    assert_eq!(duration_ns(48_000, 48_000), Some(1_000_000_000));
    assert_eq!(duration_ns(1, 3), Some(333_333_333));
    assert_eq!(duration_ns(1, 0), None);
}

#[test]
fn adts_frames_of_several_blocks_count_each() {
    let data: Vec<u8> = (0..3).flat_map(|_| adts_blocks(300, 2)).collect();
    let r = crate::probe(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(r.duration_ns, Some(3 * 2048 * 1_000_000_000 / 48_000));
}

/// An MPEG-1 layer III frame of 417 bytes: 128 kbit/s at 44.1 kHz, the rest zeros.
fn mp3_frame() -> Vec<u8> {
    let mut f = vec![0u8; 417];
    f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    f
}

#[test]
fn a_run_of_sync_bytes_after_the_frames_is_read_once() {
    // Two frames, then 256 KiB that each look like a sync byte and start no frame.
    let mut data = [mp3_frame(), mp3_frame()].concat();
    data.resize(data.len() + 256 * 1024, 0xFF);
    COPIED.with(|c| c.set(0));
    let r = crate::probe(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(r.duration_ns, Some(2 * 1152 * 1_000_000_000 / 44_100));
    // The window, a few headers and the first frames' bytes: not a window per byte.
    let copied = COPIED.with(std::cell::Cell::get);
    assert!(copied < 4 * data.len() as u64, "{copied} bytes copied");
}

/// Packs `fields`, each a value and its width in bits, most significant bit first.
fn pack(fields: &[(u64, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u64, 0u32);
    for &(value, width) in fields {
        for i in (0..width).rev() {
            acc = acc << 1 | (value >> i) & 1;
            bits += 1;
            if bits == 8 {
                out.push(acc as u8);
                (acc, bits) = (0, 0);
            }
        }
    }
    if bits > 0 {
        out.push((acc << (8 - bits)) as u8);
    }
    out
}

/// An E-AC-3 frame of 64 words with only its header (ETSI TS 102 366, E.1.2.2): independent
/// substream `substream`, 48 kHz, six blocks, 3/2 with LFE, bsid 16, no metadata, and the JOC
/// extension in its additional information (ETSI TS 103 420) where `joc` says.
fn eac3_frame(substream: u64, joc: bool) -> Vec<u8> {
    let mut fields = vec![
        (0x0B77, 16),
        (0, 2),
        (substream, 3),
        (63, 11),
        (0, 2),
        (3, 2),
        (7, 3),
        (1, 1),
        (16, 5),
        (31, 5),
        (0, 1),
        (0, 1),
        (0, 1),
    ];
    if joc {
        fields.extend([(1, 1), (1, 6), (0, 7), (1, 1), (16, 8)]);
    } else {
        fields.push((0, 1));
    }
    let mut f = pack(&fields);
    f.resize(128, 0);
    f
}

#[test]
fn e_ac3_counts_the_first_programs_frames_and_tells_atmos() {
    // Three programs of two: substream 0 with JOC, and an independent substream 1 of the same
    // time, which adds no length.
    let data: Vec<u8> = (0..3)
        .flat_map(|_| [eac3_frame(0, true), eac3_frame(1, false)].concat())
        .collect();
    let r = crate::probe(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(
        (r.container, r.streams[0].codec.clone()),
        (Container::Eac3, Codec::Eac3)
    );
    let Details::Audio(a) = &r.streams[0].details else {
        panic!("not audio");
    };
    assert_eq!((a.channels, a.atmos), (Some(6), Some(true)));
    assert_eq!(r.duration_ns, Some(3 * 1536 * 1_000_000_000 / 48_000));
}
