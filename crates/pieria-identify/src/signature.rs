//! Telling a file's kind from its bytes: signatures at its start, the few formats that sign
//! elsewhere, and text. `docs/observations/file-signatures.md` says where each comes from.

use pieria_core::{Error, Limits, Source};

use crate::kind::Kind;
use crate::part::read;
use crate::{text, zip};

/// How much of the start is looked at: past the second descriptor of a disc image.
const HEAD: usize = 64 * 1024;

/// The kind of file `source` holds, by its signature.
pub(crate) fn detect<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Kind, Error> {
    let head = read(source, 0, HEAD)?;
    if head.is_empty() {
        return Ok(Kind::Empty);
    }
    if head.starts_with(b"MZ") {
        // Every program since Windows 95 has its real header where byte 60 says.
        let at = le32(&head, 60).unwrap_or(u32::MAX);
        if read(source, u64::from(at), 4)? == *b"PE\0\0" {
            return Ok(Kind::WindowsProgram);
        }
    }
    match start(&head) {
        Some(Kind::Zip) => return zip::kind(source, &head, limits),
        Some(kind) => return Ok(kind),
        None => {}
    }
    if let Some(kind) = inside(&head) {
        return Ok(kind);
    }
    let size = source.size().unwrap_or(0);
    if let Some(at) = size.checked_sub(512) {
        let trailer = read(source, at, 8)?;
        if trailer.starts_with(b"koly") {
            return Ok(Kind::AppleDiskImage);
        }
        if trailer == b"conectix" {
            return Ok(Kind::Vhd);
        }
    }
    let kind = text::kind(&head).unwrap_or(Kind::Unknown);
    if kind == Kind::Text && size > HEAD as u64 {
        // A text of no kind is one to its end; other data may only start like text.
        let end = read(source, size.saturating_sub(4096), 4096)?;
        return Ok(text::kind(&end).map_or(Kind::Unknown, |_| kind));
    }
    Ok(kind)
}

/// The kind whose signature starts `head`.
#[rustfmt::skip]
pub(crate) fn start(head: &[u8]) -> Option<Kind> {
    /// Signatures no other file starts with by chance.
    const STARTS: &[(&[u8], Kind)] = &[
        (b"\x1A\x45\xDF\xA3", Kind::Matroska),
        (b"OggS", Kind::Ogg),
        (b"\x30\x26\xB2\x75\x8E\x66\xCF\x11\xA6\xD9\x00\xAA\x00\x62\xCE\x6C", Kind::Asf),
        (b"FLV\x01", Kind::Flv),
        (b"DKIF", Kind::Ivf),
        (b"fLaC", Kind::Flac),
        (b"wvpk", Kind::WavPack),
        (b"DTSHDHDR", Kind::Dts),
        (b"\x00\x00\x01\xBA", Kind::MpegPs),
        (b"\x00\x00\x00\x01", Kind::VideoStream),
        (b"\x12\x00\x0A", Kind::VideoStream),
        (b"\xFF\xD8\xFF", Kind::Jpeg),
        (b"\x89PNG\r\n\x1A\n", Kind::Png),
        (b"GIF87a", Kind::Gif),
        (b"GIF89a", Kind::Gif),
        (b"II\x2A\x00", Kind::Tiff),
        (b"MM\x00\x2A", Kind::Tiff),
        (b"\x00\x00\x00\x0CJXL \r\n\x87\n", Kind::JpegXl),
        (b"OTTO", Kind::OpenType),
        (b"ttcf", Kind::FontCollection),
        (b"wOFF", Kind::Woff),
        (b"wOF2", Kind::Woff2),
        (b"%PDF-", Kind::Pdf),
        (b"AT&TFORM", Kind::DjVu),
        (b"\x7FELF", Kind::Elf),
        (b"\xFE\xED\xFA\xCE", Kind::MachO),
        (b"\xFE\xED\xFA\xCF", Kind::MachO),
        (b"\xCE\xFA\xED\xFE", Kind::MachO),
        (b"\xCF\xFA\xED\xFE", Kind::MachO),
        (b"\x00asm", Kind::WebAssembly),
        (b"\x4C\x00\x00\x00\x01\x14\x02\x00\x00\x00\x00\x00\xC0\x00\x00\x00\x00\x00\x00\x46", Kind::WindowsShortcut),
        (b"!<arch>\ndebian-binary", Kind::DebianPackage),
        (b"\xED\xAB\xEE\xDB", Kind::RpmPackage),
        (b"xar!", Kind::MacPackage),
        (b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1", Kind::CompoundFile),
        (b"conectix", Kind::Vhd),
        (b"vhdxfile", Kind::Vhdx),
        (b"PK\x03\x04", Kind::Zip),
        (b"PK\x05\x06", Kind::Zip),
        (b"Rar!\x1A\x07", Kind::Rar),
        (b"7z\xBC\xAF\x27\x1C", Kind::SevenZip),
        (b"\x1F\x8B\x08", Kind::Gzip),
        (b"\xFD7zXZ\x00", Kind::Xz),
        (b"\x28\xB5\x2F\xFD", Kind::Zstandard),
        (b"MSCF\x00\x00\x00\x00", Kind::Cabinet),
    ];
    if let Some((_, kind)) = STARTS.iter().find(|(magic, _)| head.starts_with(magic)) {
        return Some(*kind);
    }
    weaker(head)
}

/// Signatures of a few bytes, or in two places, taken with what the format says goes with them.
fn weaker(head: &[u8]) -> Option<Kind> {
    let at = |from: usize, len: usize| head.get(from..from.checked_add(len)?);
    match head {
        [b'R', b'I', b'F', b'F', ..] | [b'R', b'F', b'6', b'4', ..] => match at(8, 4)? {
            b"AVI " => Some(Kind::Avi),
            b"WAVE" => Some(Kind::Wave),
            b"WEBP" => Some(Kind::WebP),
            _ => None,
        },
        // Then the version times a thousand, 3584 to 4095.
        [b'M', b'A', b'C', b' ' | b'F', _, 0x0E | 0x0F, ..] => Some(Kind::Ape),
        // The first packet after the marker, and the stream's version in the lower four bits.
        [b'M', b'P', b'C', b'K', b'A'..=b'Z', b'A'..=b'Z', ..] => Some(Kind::Musepack),
        [b'M', b'P', b'+', version, ..] if version & 15 == 7 => Some(Kind::Musepack),
        [b'B', b'W', b'6', b'4', ..] if at(8, 4)? == b"WAVE" => Some(Kind::Wave),
        [b'F', b'O', b'R', b'M', ..] if matches!(at(8, 4)?, b"AIFF" | b"AIFC") => Some(Kind::Aiff),
        // Before its version, a universal binary counts its processors, and a class file has a
        // number of 45 or more.
        [0xCA, 0xFE, 0xBA, 0xBE, ..] => match be32(head, 4)? {
            1..=30 => Some(Kind::MachO),
            v if v & 0xFFFF >= 45 => Some(Kind::JavaClass),
            _ => None,
        },
        // The size of the file, then four bytes of zeros, and the header's own size.
        [b'B', b'M', ..] => {
            (be32(head, 6)? == 0 && (12..=124).contains(&le32(head, 14)?)).then_some(Kind::Bmp)
        }
        [b'B', b'Z', b'h', b'1'..=b'9', rest @ ..] => (rest.starts_with(b"1AY&SY")
            || rest.starts_with(b"\x17\x72\x45\x38\x50\x90"))
        .then_some(Kind::Bzip2),
        [0, 1, 0, 0, ..] | [b't', b'r', b'u', b'e', ..] => {
            // The number of tables, then the largest power of two in it times 16.
            let word = |i| at(i, 2).map(|b| b.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)));
            let tables = word(4).filter(|t| *t > 0)?;
            (word(6)? == 16 << tables.ilog2()).then_some(Kind::TrueType)
        }
        // A presentation time, a decode time, then the first segment: a composition.
        [b'P', b'G', ..] => (*head.get(10)? == 0x16).then_some(Kind::Pgs),
        [0, 0, 1, 0x0F | 0xB3, ..] => Some(Kind::VideoStream),
        // MPEG-4 video: a sequence of objects, a layer, or an object and its layer. 0x27 also
        // starts an H.264 parameter set.
        [0, 0, 1, 0xB0 | 0x20..=0x2F, ..] | [0, 0, 1, ..=0x1F, 0, 0, 1, 0x20..=0x2F, ..] => {
            Some(Kind::VideoStream)
        }
        // An H.264 or H.265 parameter set after a start code of three bytes.
        [0, 0, 1, 0x40 | 0x42 | 0x46 | 0x67 | 0x09, ..] => Some(Kind::VideoStream),
        _ => base_media(head),
    }
}

/// Files of ISO base media boxes, told by the first box and its brand.
fn base_media(head: &[u8]) -> Option<Kind> {
    match head.get(4..8)? {
        b"ftyp" => match head.get(8..12)? {
            b"avif" | b"avis" => Some(Kind::Avif),
            b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" | b"msf1" => Some(Kind::Heif),
            b"qt  " => Some(Kind::QuickTime),
            _ => Some(Kind::Mp4),
        },
        b"styp" | b"moof" | b"sidx" => Some(Kind::Mp4Segment),
        b"moov" | b"mdat" | b"wide" | b"pnot" => Some(Kind::QuickTime),
        _ => None,
    }
}

/// Formats that sign further in.
fn inside(head: &[u8]) -> Option<Kind> {
    let has = |at: usize, sign: &[u8]| head.get(at..).is_some_and(|h| h.starts_with(sign));
    if has(257, b"ustar") {
        return Some(Kind::Tar);
    }
    if has(60, b"BOOKMOBI") {
        return Some(Kind::Mobipocket);
    }
    // A binary property list of a few hundred bytes with the key a `.webloc` file has.
    if has(0, b"bplist00") && head.len() < 4096 && head.windows(4).any(|w| w == b"\x53URL") {
        return Some(Kind::WebLocation);
    }
    // A disc's volume descriptors, from its 17th sector of 2,048 bytes on.
    let descriptor = |sign| (16..31).any(|sector| has(sector * 2048 + 1, sign));
    if descriptor(b"NSR02") || descriptor(b"NSR03") {
        return Some(Kind::Udf);
    }
    has(16 * 2048 + 1, b"CD001").then_some(Kind::Iso9660)
}

/// The four bytes at `at`, the lowest first.
pub(crate) fn le32(data: &[u8], at: usize) -> Option<u32> {
    be32(data, at).map(u32::swap_bytes)
}

/// The four bytes at `at`, the highest first.
pub(crate) fn be32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*bytes))
}

#[cfg(test)]
mod tests;
