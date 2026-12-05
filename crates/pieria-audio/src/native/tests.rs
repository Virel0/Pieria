use super::*;

#[test]
fn tells_files_by_their_first_bytes() {
    assert_eq!(Native::of(b"fLaC\0\0\0\x22"), Some(Native::Flac));
    assert_eq!(Native::of(b"RIFF"), Some(Native::Pcm));
    assert_eq!(Native::of(b"FORM"), Some(Native::Pcm));
    assert_eq!(Native::of(&[0x0B, 0x77, 0x12, 0x34]), Some(Native::Ac3));
    assert_eq!(Native::of(&[0x7F, 0xFE, 0x80, 0x01]), Some(Native::Dts));
    // Matroska, a transport stream, an MP4 box and too little to tell.
    assert_eq!(Native::of(&[0x1A, 0x45, 0xDF, 0xA3]), None);
    assert_eq!(Native::of(&[0x47, 0x40, 0x00, 0x10]), None);
    assert_eq!(Native::of(b"\0\0\0\x20ftyp"), None);
    assert_eq!(Native::of(&[0x0B]), None);
}

#[test]
fn looks_past_an_id3_tag_for_flacs_marker() {
    // A tag of 5 bytes after its header, then FLAC's marker, or an MP3 frame.
    let tag = b"ID3\x04\x00\x00\x00\x00\x00\x05TIT2x";
    let flac = [&tag[..], b"fLaC"].concat();
    let mp3 = [&tag[..], &[0xFF, 0xFB, 0x90, 0x00]].concat();
    assert_eq!(Native::sniff(flac.as_slice()), Ok(Some(Native::Flac)));
    assert_eq!(Native::sniff(mp3.as_slice()), Ok(Some(Native::Mp3)));
    assert_eq!(Native::sniff(&tag[..4]), Ok(None));
}
