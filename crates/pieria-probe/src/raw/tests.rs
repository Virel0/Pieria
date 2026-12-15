use super::*;

#[test]
fn tells_files_by_their_first_bytes() {
    assert_eq!(RawFile::of(b"fLaC\0\0\0\x22"), Some(RawFile::Flac));
    assert_eq!(RawFile::of(b"RIFF"), Some(RawFile::Pcm));
    assert_eq!(RawFile::of(b"FORM"), Some(RawFile::Pcm));
    assert_eq!(RawFile::of(b"wvpk"), Some(RawFile::WavPack));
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
    assert_eq!(RawFile::sniff(&tag[..4]), Ok(None));
    assert_eq!(id3_end(tag), Some(15));
    // Sizes are seven bits a byte; a footer adds 10.
    assert_eq!(id3_end(b"ID3\x04\x00\x00\x00\x00\x01\x00"), Some(10 + 128));
    assert_eq!(id3_end(b"ID3\x04\x00\x10\x00\x00\x00\x05"), Some(25));
    assert_eq!(id3_end(b"ID3\x04\x00"), None);
}

/// An ADTS frame of `len` bytes: AAC LC, 48 kHz, stereo, the rest zeros.
fn adts(len: usize) -> Vec<u8> {
    let mut f = vec![0u8; len];
    let n = len as u32;
    f[..7].copy_from_slice(&[
        0xFF,
        0xF1,
        0x4C,
        0x80 | (n >> 11) as u8,
        (n >> 3) as u8,
        ((n & 7) << 5) as u8 | 0x1F,
        0xFC,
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
