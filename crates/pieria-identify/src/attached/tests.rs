use pieria_mkv::AttachedFile;

use crate::kind::{Group, Kind};
use crate::testing::{committed, film, quick};

fn file<'a>(name: &'a str, media_type: &'a str, data: &'a [u8]) -> AttachedFile<'a> {
    let uid = name.len() as u64 + 1;
    AttachedFile {
        uid,
        name,
        media_type,
        description: None,
        data,
    }
}

#[test]
fn attached_files_are_told_by_their_bytes() {
    let font = b"\0\x01\0\0\0\x0C\0\x80\0\x03\0\x40 and its tables";
    let archive = b"7z\xBC\xAF\x27\x1C\0\x04 and so on";
    let film = film(
        5,
        100,
        5,
        &[
            file("Sans.ttf", "application/x-truetype-font", font),
            file("Sans.otf", "font/otf", font),
            file("cover.jpg", "image/jpeg", archive),
            file("notes", "application/octet-stream", b"#!/bin/sh\n"),
        ],
    );
    let found = quick(&film).attachments.unwrap();
    let kinds: Vec<_> = found
        .iter()
        .map(|a| (a.kind, a.type_fits, a.extension_fits))
        .collect();
    let want = [
        (Kind::TrueType, Some(true), Some(true)),
        (Kind::TrueType, Some(true), Some(true)),
        (Kind::SevenZip, Some(false), Some(false)),
        (Kind::Script, None, None),
    ];
    assert_eq!(kinds, want);
    let cover = &found[2];
    assert_eq!((cover.index, cover.size), (4, archive.len() as u64));
    assert_eq!(
        (cover.name.as_str(), cover.claimed_type.as_str()),
        ("cover.jpg", "image/jpeg")
    );
    assert_eq!(cover.group, Group::Archive);
}

/// In each kind of music file, the cover is a JPEG or a PNG; with its first bytes changed, it's
/// neither.
#[test]
fn a_music_files_pictures_are_told_too() {
    for name in ["cover.flac", "cover.mp3", "cover.m4a"] {
        let mut data = committed(&format!("pieria-probe/tests/files/{name}"));
        let found = quick(&data).attachments.unwrap();
        assert!(!found.is_empty(), "{name}");
        assert!(
            found.iter().all(|a| a.type_fits == Some(true)),
            "{name}: {found:?}"
        );
        assert!(found.iter().all(|a| a.group == Group::Picture), "{name}");
        let signs: [&[u8]; 2] = [b"\xFF\xD8\xFF", b"\x89PNG"];
        for i in 0..data.len() {
            if signs.iter().any(|s| data[i..].starts_with(s)) {
                data[i..i + 3].copy_from_slice(b"Rar");
                data[i + 3] = b'!';
                data[i + 4..i + 6].copy_from_slice(&[0x1A, 7]);
            }
        }
        let found = quick(&data).attachments.unwrap();
        assert!(
            found.iter().all(|a| a.kind == Kind::Rar),
            "{name}: {found:?}"
        );
        assert!(found.iter().all(|a| a.type_fits == Some(false)), "{name}");
    }
}

#[test]
fn a_type_is_known_by_all_its_names() {
    assert_eq!(Kind::Jpeg.fits_type("image/JPG "), Some(true));
    assert_eq!(Kind::Png.fits_type("image/jpeg"), Some(false));
    assert_eq!(Kind::JpegXl.fits_type("image/jxl"), Some(true));
    assert_eq!(Kind::WindowsProgram.fits_type("font/ttf"), Some(false));
    assert_eq!(Kind::Script.fits_type("text/plain"), Some(false));
    assert_eq!(Kind::Text.fits_type("text/plain"), Some(true));
    assert_eq!(Kind::Text.fits_type("-->"), None);
    assert_eq!(Kind::Unknown.fits_type(""), None);
}
