//! Ordinary tag extraction can return a usable prefix after damaged metadata.
//! A book may be named and matched for import from that answer. Require a single
//! complete, understood tag area that agrees with the report before publishing.
use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_probe::{Container, Report};
use std::collections::BTreeMap;

type Tags = BTreeMap<String, String>;
const MAX: usize = 512 * 1024;

fn decline() -> Error {
    Error::Unsupported {
        at: 0,
        what: "unverified audiobook metadata",
    }
}

pub(super) fn inspect(source: &impl Source, limits: &Limits) -> Result<Report, Error> {
    let report = pieria_probe::probe(source, limits)?;
    let tags = match report.container {
        Container::Mp4 => mp4(source, &report),
        Container::Flac if report.chapters.is_empty() => flac(source),
        _ => None,
    }
    .ok_or_else(decline)?;
    if tags != report.tags || tags.is_empty() {
        return Err(decline());
    }
    Ok(report)
}

fn add(tags: &mut Tags, key: &str, value: &[u8]) -> Option<()> {
    let value = std::str::from_utf8(value).ok()?;
    if value.trim().is_empty() || value.contains(['\0', '\u{fffd}']) || tags.contains_key(key) {
        return None;
    }
    tags.insert(key.to_owned(), value.to_owned());
    Some(())
}

fn block(source: &impl Source, at: u64, len: u64) -> Option<Vec<u8>> {
    let n = usize::try_from(len).ok()?;
    if n > MAX {
        return None;
    }
    let mut data = vec![0; n];
    read_exact_at(source, at, &mut data).ok()?;
    Some(data)
}

// Exclude leading ID3, CUESHEET, unknown blocks, more than one comment area
// and chapter-bearing Vorbis keys. Ignore padding and seek tables.
fn flac(source: &impl Source) -> Option<Tags> {
    if block(source, 0, 4)? != b"fLaC" {
        return None;
    }
    let mut at = 4u64;
    let mut tags = None;
    for i in 0..64 {
        let mut header = [0; 4];
        read_exact_at(source, at, &mut header).ok()?;
        let [kind, a, b, c] = header;
        let len = u64::from(u32::from_be_bytes([0, a, b, c]));
        at = at.checked_add(4)?;
        match (i, kind & 127) {
            (0, 0) if len == 34 => {}
            (0, _) => return None,
            (_, 1 | 3) => {}
            (_, 4) if tags.is_none() => tags = Some(comments(&block(source, at, len)?)?),
            _ => return None,
        }
        at = at.checked_add(len)?;
        if at >= source.size()? {
            return None;
        }
        if kind & 128 != 0 {
            return tags;
        }
    }
    None
}

fn take<'a>(input: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (part, rest) = input.split_at_checked(n)?;
    *input = rest;
    Some(part)
}
fn count(input: &mut &[u8]) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(take(input, 4)?.try_into().ok()?)).ok()
}
fn field<'a>(input: &mut &'a [u8]) -> Option<&'a str> {
    let n = count(input)?;
    std::str::from_utf8(take(input, n)?).ok()
}

fn comments(mut input: &[u8]) -> Option<Tags> {
    field(&mut input)?;
    let n = count(&mut input)?;
    if n > 512 {
        return None;
    }
    let mut tags = Tags::new();
    for _ in 0..n {
        let (key, value) = field(&mut input)?.split_once('=')?;
        let lower = key.to_ascii_lowercase();
        let name = match lower.as_str() {
            "encoder" => continue,
            "albumartist" => "album_artist",
            "description" => "comment",
            "tracknumber" => "track",
            "discnumber" => "disc",
            "artist" | "title" | "album" | "album_artist" | "composer" | "narrator" | "isbn"
            | "genre" | "language" | "date" | "comment" | "publisher" | "year" | "synopsis"
            | "track" | "disc" => &lower,
            _ => return None,
        };
        add(&mut tags, name, value.as_bytes())?;
    }
    input.is_empty().then_some(tags)
}

// The one `wanted` atom between `at` and `end`, by the atoms' headers alone. Decline a second
// one, a kind neither wanted nor `known`, and anything but ordinary 32-bit atoms.
fn find(
    source: &impl Source,
    mut at: u64,
    end: u64,
    wanted: [u8; 4],
    known: &[[u8; 4]],
) -> Option<(u64, u64)> {
    let mut found = None;
    for _ in 0..64 {
        if at == end {
            break;
        }
        let mut head = [0; 8];
        read_exact_at(source, at, &mut head).ok()?;
        let [a, b, c, d, kind @ ..] = head;
        let size = u64::from(u32::from_be_bytes([a, b, c, d]));
        if size < 8 || size > end.checked_sub(at)? {
            return None;
        }
        if kind == wanted && found.is_none() {
            found = Some((at + 8, size - 8));
        } else if !known.contains(&kind) {
            return None;
        }
        at += size;
    }
    found.filter(|_| at == end)
}

// Skip the media payload and the tracks by their declared sizes: a long book's sample
// tables alone take megabytes.
fn mp4(source: &impl Source, report: &Report) -> Option<Tags> {
    let top = [*b"ftyp", *b"mdat", *b"free", *b"wide"];
    let (at, size) = find(source, 0, source.size()?, *b"moov", &top)?;
    let movie = [*b"mvhd", *b"trak", *b"free"];
    let (at, size) = find(source, at, at + size, *b"udta", &movie)?;
    let bytes = block(source, at, size)?;
    let mut rest = bytes.as_slice();
    let mut meta = None;
    let mut chapters = false;
    while !rest.is_empty() {
        let (kind, data) = atom(&mut rest)?;
        match kind {
            b"meta" if meta.is_none() => meta = Some(data.strip_prefix(&[0; 4])?),
            b"chpl" if !chapters => {
                verify_chapters(data, report)?;
                chapters = true;
            }
            _ => return None,
        }
    }
    if chapters == report.chapters.is_empty() {
        return None;
    }
    let mut rest = meta?;
    let (kind, handler) = atom(&mut rest)?;
    if kind != b"hdlr" || handler.get(8..12)? != b"mdir" {
        return None;
    }
    let (kind, items) = atom(&mut rest)?;
    if !rest.is_empty() || kind != b"ilst" {
        return None;
    }
    metadata(items)
}

// Require the Nero list to agree with the QuickTime chapter track when present.
// This excludes partial lists, shifted edits and truncated titles.
fn verify_chapters(mut data: &[u8], report: &Report) -> Option<()> {
    if take(&mut data, 8)? != [1, 0, 0, 0, 0, 0, 0, 0]
        || usize::from(*take(&mut data, 1)?.first()?) != report.chapters.len()
    {
        return None;
    }
    for chapter in &report.chapters {
        let start = u64::from_be_bytes(take(&mut data, 8)?.try_into().ok()?).checked_mul(100)?;
        let n = usize::from(*take(&mut data, 1)?.first()?);
        let title = std::str::from_utf8(take(&mut data, n)?).ok()?;
        if start != chapter.start_ns
            || Some(title) != chapter.title.as_deref()
            || title.contains(['\0', '\u{fffd}'])
        {
            return None;
        }
    }
    data.is_empty().then_some(())
}

fn atom<'a>(input: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let len = usize::try_from(u32::from_be_bytes(take(input, 4)?.try_into().ok()?)).ok()?;
    Some((take(input, 4)?, take(input, len.checked_sub(8)?)?))
}

fn metadata(mut data: &[u8]) -> Option<Tags> {
    let mut tags = Tags::new();
    while !data.is_empty() {
        let (kind, mut item) = atom(&mut data)?;
        let (key, body) = atom(&mut item)?;
        if key != b"data" || !item.is_empty() {
            return None;
        }
        let text = body.strip_prefix(&[0, 0, 0, 1, 0, 0, 0, 0])?;
        let name = match kind {
            b"\xa9too" => continue,
            b"\xa9nam" => "title",
            b"\xa9ART" => "artist",
            b"aART" => "album_artist",
            b"\xa9alb" => "album",
            b"\xa9wrt" => "composer",
            b"\xa9day" => "date",
            b"\xa9gen" => "genre",
            b"\xa9cmt" => "comment",
            b"desc" => "description",
            b"ldes" => "synopsis",
            b"cprt" => "copyright",
            _ => return None,
        };
        add(&mut tags, name, text)?;
    }
    Some(tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_complete_unique_mp4_items() {
        let title = b"\0\0\0\x1c\xa9nam\0\0\0\x14data\0\0\0\x01\0\0\0\0Book";
        let author = b"\0\0\0\x1c\xa9ART\0\0\0\x14data\0\0\0\x01\0\0\0\0Name";
        let valid = [title.as_slice(), author.as_slice()].concat();
        assert_eq!(
            metadata(&valid),
            Some(Tags::from([
                ("title".into(), "Book".into()),
                ("artist".into(), "Name".into()),
            ]))
        );
        for cut in title.len() + 1..valid.len() {
            assert!(valid.get(..cut).and_then(metadata).is_none());
        }
        for bad in [
            [title.as_slice(), title.as_slice()].concat(),
            [valid.as_slice(), &[0]].concat(),
            b"\0\0\0\x1c\xa9nam\0\0\0\x14data\0\0\0\x01\0\0\0\0Bo\0k".to_vec(),
        ] {
            assert!(metadata(&bad).is_none());
        }
    }
}
