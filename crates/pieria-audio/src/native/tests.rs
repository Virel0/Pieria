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
    assert_eq!(
        Native::sniff(flac.as_slice(), &Limits::default()),
        Ok(Some(Native::Flac))
    );
    assert_eq!(
        Native::sniff(mp3.as_slice(), &Limits::default()),
        Ok(Some(Native::Mp3))
    );
    assert_eq!(Native::sniff(&tag[..4], &Limits::default()), Ok(None));
}

#[test]
fn reads_a_blu_ray_stream_starting_like_ac3_as_a_stream() {
    // A Blu-ray transport stream whose first packet's timestamp starts as an AC-3 frame does.
    let mut m2ts = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files/pcm.m2ts"))
        .unwrap_or_default();
    assert_eq!(m2ts.get(4), Some(&0x47));
    if let Some(head) = m2ts.get_mut(..2) {
        head.copy_from_slice(&[0x0B, 0x77]);
    }
    assert_eq!(Native::sniff(m2ts.as_slice(), &Limits::default()), Ok(None));
    // A raw AC-3 stream whose fifth byte is a transport stream's sync byte stays raw: this one
    // from its second frame.
    let ac3 = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../pieria-probe/tests/files/ac3-44k-56.ac3"
    ))
    .unwrap_or_default();
    let second = (1..ac3.len())
        .find(|&i| {
            ac3.get(i..)
                .is_some_and(|rest| rest.starts_with(&[0x0B, 0x77]))
        })
        .unwrap_or_default();
    let ac3 = ac3.get(second..).unwrap_or_default();
    assert_eq!(ac3.get(4), Some(&0x47));
    assert_eq!(
        Native::sniff(ac3, &Limits::default()),
        Ok(Some(Native::Ac3))
    );
}
