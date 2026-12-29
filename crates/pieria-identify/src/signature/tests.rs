use super::*;

fn of(data: &[u8]) -> Kind {
    detect(data, &Limits::default()).unwrap()
}

/// `sign` at byte `at` of `len` zeros.
fn placed(len: usize, at: usize, sign: &[u8]) -> Vec<u8> {
    let mut data = vec![0; len];
    data[at..at + sign.len()].copy_from_slice(sign);
    data
}

/// The start of a Windows program: its real header where byte 60 says.
fn program() -> Vec<u8> {
    let mut data = placed(256, 128, b"PE\0\0");
    data[..2].copy_from_slice(b"MZ");
    data[60] = 128;
    data
}

#[test]
fn programs_and_installers() {
    assert_eq!(of(&program()), Kind::WindowsProgram);
    let mut nowhere = program();
    nowhere[60] = 100;
    assert_eq!(of(&nowhere), Kind::Unknown, "two letters aren't a program");
    assert_eq!(of(b"\x7FELF\x02\x01\x01\0"), Kind::Elf);
    assert_eq!(of(b"\xCF\xFA\xED\xFE\x0C\0\0\x01"), Kind::MachO);
    assert_eq!(of(b"\xCA\xFE\xBA\xBE\0\0\0\x02"), Kind::MachO);
    assert_eq!(of(b"\xCA\xFE\xBA\xBE\0\0\0\x41"), Kind::JavaClass);
    assert_eq!(of(b"!<arch>\ndebian-binary   0"), Kind::DebianPackage);
    assert_eq!(of(b"\xED\xAB\xEE\xDB\x03\0"), Kind::RpmPackage);
    assert_eq!(of(b"xar!\0\x1C\0\x01"), Kind::MacPackage);
    assert_eq!(
        of(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0"),
        Kind::CompoundFile
    );
    let shortcut = b"\x4C\0\0\0\x01\x14\x02\0\0\0\0\0\xC0\0\0\0\0\0\0\x46\0";
    assert_eq!(of(shortcut), Kind::WindowsShortcut);
    assert_eq!(
        of(b"bplist00\xD1\x01\x02\x53URL\x5F\x10"),
        Kind::WebLocation
    );
    assert_eq!(of(b"bplist00\xD1\x01\x02\x53key\x5F\x10"), Kind::Unknown);
}

#[test]
fn archives_and_images_of_disks() {
    assert_eq!(of(b"Rar!\x1A\x07\x01\0"), Kind::Rar);
    assert_eq!(of(b"7z\xBC\xAF\x27\x1C\0\x04"), Kind::SevenZip);
    assert_eq!(of(b"\x1F\x8B\x08\0"), Kind::Gzip);
    assert_eq!(of(b"BZh91AY&SY\xCC"), Kind::Bzip2);
    assert_eq!(of(b"BZh9 is a name, not a file"), Kind::Text);
    assert_eq!(of(&placed(1024, 257, b"ustar\x0000")), Kind::Tar);
    assert_eq!(of(&placed(40_000, 32_769, b"CD001")), Kind::Iso9660);
    assert_eq!(of(&placed(40_000, 34_817, b"NSR02")), Kind::Udf);
    assert_eq!(of(&placed(4096, 4096 - 512, b"koly")), Kind::AppleDiskImage);
    assert_eq!(of(&placed(4096, 4096 - 512, b"conectix")), Kind::Vhd);
    assert_eq!(of(&placed(4096, 4096 - 500, b"koly")), Kind::Unknown);
}

#[test]
fn mpeg4_video_without_a_container() {
    assert_eq!(of(b"\0\0\x01\xB0\xF5\0\0\x01\xB5"), Kind::VideoStream);
    assert_eq!(of(b"\0\0\x01\x20\x08\xC8\x8D\x88"), Kind::VideoStream);
    assert_eq!(of(b"\0\0\x01\0\0\0\x01\x20\0"), Kind::VideoStream);
    // An icon starts as an object does, but no layer comes after it.
    assert_eq!(of(b"\0\0\x01\0\x01\0\x20\x20\0\0\x01\0"), Kind::Unknown);
}

#[test]
fn pictures_books_and_fonts() {
    assert_eq!(of(b"\xFF\xD8\xFF\xE0\0\x10JFIF"), Kind::Jpeg);
    assert_eq!(of(b"RIFF\x10\0\0\0WEBPVP8 "), Kind::WebP);
    assert_eq!(of(b"\0\0\0\x1Cftypavif\0\0\0\0"), Kind::Avif);
    assert_eq!(of(b"\0\0\0\x18ftypheic\0\0\0\0"), Kind::Heif);
    let bitmap = b"BM\x46\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x02\0\0\0";
    assert_eq!(of(bitmap), Kind::Bmp);
    assert_eq!(of(b"BMW, a car maker, isn't one"), Kind::Text);
    assert_eq!(of(b"%PDF-1.7\n%\xE2\xE3"), Kind::Pdf);
    assert_eq!(of(&placed(200, 60, b"BOOKMOBI")), Kind::Mobipocket);
    // Twelve tables, whose largest power of two is eight.
    assert_eq!(of(b"\0\x01\0\0\0\x0C\0\x80\0\x03\0\x40"), Kind::TrueType);
    assert_eq!(of(b"\0\x01\0\0\0\x0C\0\x40\0\x03\0\x40"), Kind::Unknown);
}

#[test]
fn nothing_and_nothing_known() {
    assert_eq!(of(b""), Kind::Empty);
    assert_eq!(of(&[0; 5000]), Kind::Unknown);
    let noise: Vec<u8> = (0..5000u32).map(|i| ((i * i * 31) >> 7) as u8).collect();
    assert_eq!(of(&noise), Kind::Unknown);
}
