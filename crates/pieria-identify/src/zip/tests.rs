use super::*;
use crate::signature::detect;

/// A ZIP archive of empty files with these names, as APPNOTE lays one out.
fn archive(names: &[&str]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for name in names {
        let at = out.len() as u32;
        let len = (name.len() as u16).to_le_bytes();
        out.extend(b"PK\x03\x04");
        out.extend([0; 22]);
        out.extend(len);
        out.extend([0; 2]);
        out.extend(name.as_bytes());
        directory.extend(b"PK\x01\x02");
        directory.extend([0; 24]);
        directory.extend(len);
        directory.extend([0; 12]);
        directory.extend(at.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    out.extend(&directory);
    out.extend(b"PK\x05\x06");
    out.extend([0; 8]);
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0; 2]);
    out
}

fn of(names: &[&str]) -> Kind {
    detect(&archive(names), &Limits::default()).unwrap()
}

#[test]
fn told_by_the_names_inside() {
    assert_eq!(of(&["film.exe", "read me.txt"]), Kind::Zip);
    assert_eq!(
        of(&["a/", "a/01.jpg", "a/02.PNG", "ComicInfo.xml"]),
        Kind::ComicArchive
    );
    assert_eq!(
        of(&["01.jpg", "Thumbs.db", "__MACOSX/._01.jpg"]),
        Kind::ComicArchive
    );
    assert_eq!(of(&["01.jpg", "02.exe"]), Kind::Zip, "not pictures alone");
    assert_eq!(of(&["ComicInfo.xml"]), Kind::Zip, "no pictures");
    assert_eq!(of(&["META-INF/MANIFEST.MF", "a.class"]), Kind::JavaArchive);
    let package = ["AndroidManifest.xml", "META-INF/MANIFEST.MF"];
    assert_eq!(of(&package), Kind::AndroidPackage);
    assert_eq!(
        of(&["[Content_Types].xml", "AppxManifest.xml"]),
        Kind::WindowsAppPackage
    );
    assert_eq!(
        of(&["[Content_Types].xml", "word/document.xml"]),
        Kind::OfficeDocument
    );
    assert_eq!(of(&["mimetypeapplication/epub+zip"]), Kind::Epub);
}

#[test]
fn a_damaged_directory_leaves_an_archive() {
    let whole = archive(&["01.jpg", "02.jpg"]);
    // The last two bytes, the comment's length, aren't needed.
    for len in 4..whole.len() - 2 {
        let cut = detect(&whole[..len], &Limits::default()).unwrap();
        assert_eq!(cut, Kind::Zip, "cut at {len}");
    }
    let tight = Limits {
        max_allocation: 8,
        ..Limits::default()
    };
    assert_eq!(detect(&whole, &tight).unwrap(), Kind::Zip);
}
