//! An ID3v2 tag (id3.org's ID3v2.2, ID3v2.3 and ID3v2.4 documents), its text frames read as
//! ffmpeg names them (`docs/observations/tag-copying.md`): the frames below by their names; a
//! `TXXX` frame by its description (by the frame's name where that is a frame's ID, as ffmpeg
//! writes what it has no frame for); a comment (`COMM`) as `comment`, or by its description
//! where it has one; lyrics (`USLT`) as `lyrics-` and their language; ID3v2.3's year, day and
//! month (`TYER`, `TDAT`) as one `date`; a genre that is an ID3v1 genre's number, bare or in
//! brackets, as its name; any other text frame by its ID. Of several strings in one frame, the
//! first counts. The encoder's settings (`TSSE`) aren't a tag.

/// Frame IDs and the names ffmpeg gives them.
const NAMES: [(&[u8; 4], &str); 20] = [
    (b"TIT2", "title"),
    (b"TPE1", "artist"),
    (b"TALB", "album"),
    (b"TPE2", "album_artist"),
    (b"TCOM", "composer"),
    (b"TDRC", "date"),
    (b"TRCK", "track"),
    (b"TPOS", "disc"),
    (b"TCON", "genre"),
    (b"TCOP", "copyright"),
    (b"TIT1", "grouping"),
    (b"TLAN", "language"),
    (b"TPUB", "publisher"),
    (b"TPE3", "performer"),
    (b"TENC", "encoded_by"),
    (b"TSOT", "title-sort"),
    (b"TSOP", "artist-sort"),
    (b"TSOA", "album-sort"),
    (b"TCMP", "compilation"),
    (b"TYER", "date"),
];

/// ID3v2.2's three-letter IDs of the frames read, and their ID3v2.3 IDs.
const SHORT: [(&[u8; 3], &[u8; 4]); 19] = [
    (b"TT2", b"TIT2"),
    (b"TP1", b"TPE1"),
    (b"TAL", b"TALB"),
    (b"TP2", b"TPE2"),
    (b"TCM", b"TCOM"),
    (b"TRK", b"TRCK"),
    (b"TPA", b"TPOS"),
    (b"TCO", b"TCON"),
    (b"TCR", b"TCOP"),
    (b"TT1", b"TIT1"),
    (b"TLA", b"TLAN"),
    (b"TPB", b"TPUB"),
    (b"TP3", b"TPE3"),
    (b"TEN", b"TENC"),
    (b"TCP", b"TCMP"),
    (b"TYE", b"TYER"),
    (b"TDA", b"TDAT"),
    (b"TXX", b"TXXX"),
    (b"COM", b"COMM"),
];

/// ID3v1's genres, as ffmpeg names them (numbers 0 to 79).
const GENRES: [&str; 80] = [
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "AlternRock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychedelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
];

/// The whole tag's size, header included, if `head` starts one.
pub(super) fn tag_size(head: &[u8]) -> Option<u64> {
    let [b'I', b'D', b'3', major, _, flags, a, b, c, d, ..] = *head else {
        return None;
    };
    if !(2..=4).contains(&major) || [a, b, c, d].iter().any(|&x| x & 0x80 != 0) {
        return None;
    }
    let footer = if major == 4 && flags & 0x10 != 0 {
        10
    } else {
        0
    };
    Some(10 + u64::from(syncsafe([a, b, c, d])) + footer)
}

/// The tags of a whole ID3v2 tag. A frame cut short ends the reading.
pub(super) fn frames(tag: &[u8]) -> Vec<(String, String)> {
    let mut tags = super::Gathered::default();
    let Some(&[_, _, _, major, _, flags, a, b, c, d]) = tag.get(..10) else {
        return tags.into_vec();
    };
    // ID3v2.2's compression flag: its scheme was never defined, so the tag can't be read.
    if major == 2 && flags & 0x40 != 0 {
        return tags.into_vec();
    }
    let size = usize::try_from(syncsafe([a, b, c, d])).unwrap_or(usize::MAX);
    let body = tag.get(10..).unwrap_or_default();
    let body = body.get(..size.min(body.len())).unwrap_or_default();
    // ID3v2.3 unsynchronises the whole tag; ID3v2.4 each frame on its own.
    let whole = if major < 4 && flags & 0x80 != 0 {
        resync(body)
    } else {
        body.to_vec()
    };
    let mut at = extended_header(&whole, major, flags);
    let (mut year, mut day) = (None, None);
    while let Some((id, frame_flags, data, next)) = frame(&whole, at, major) {
        at = next;
        let data = match frame_data(data, major, frame_flags) {
            Some(data) => data,
            None => continue,
        };
        match &id {
            b"TYER" => year = first_text(&data),
            b"TDAT" => day = first_text(&data),
            _ => read_frame(&mut tags, &id, &data),
        }
    }
    if let Some(year) = year {
        let date = match day.filter(|d| d.len() == 4 && d.bytes().all(|b| b.is_ascii_digit())) {
            Some(d) => format!(
                "{year}-{}-{}",
                d.get(2..4).unwrap_or(""),
                d.get(..2).unwrap_or("")
            ),
            None => year,
        };
        tags.add("date", &date);
    }
    tags.into_vec()
}

/// The chapters of a whole ID3v2 tag: its `CHAP` frames (id3.org's ID3v2 Chapter Frame
/// Addendum), each an element ID, start and end times in milliseconds, two byte offsets, and
/// frames of its own, of which the title (`TIT2`) is read; in the tag's order, as ffprobe gives
/// them. A frame cut short ends the reading.
pub(crate) fn chapters(tag: &[u8]) -> Vec<crate::Chapter> {
    let mut out = Vec::new();
    let Some(&[_, _, _, major, _, flags, a, b, c, d]) = tag.get(..10) else {
        return out;
    };
    // ID3v2.2 has no chapter frames, and its compressed tags can't be read.
    if major < 3 {
        return out;
    }
    let size = usize::try_from(syncsafe([a, b, c, d])).unwrap_or(usize::MAX);
    let body = tag.get(10..).unwrap_or_default();
    let body = body.get(..size.min(body.len())).unwrap_or_default();
    let whole = if major < 4 && flags & 0x80 != 0 {
        resync(body)
    } else {
        body.to_vec()
    };
    let mut at = extended_header(&whole, major, flags);
    while let Some((id, frame_flags, data, next)) = frame(&whole, at, major) {
        at = next;
        if &id != b"CHAP" {
            continue;
        }
        if let Some(chapter) = frame_data(data, major, frame_flags).and_then(|d| chapter(&d, major))
        {
            out.push(chapter);
        }
    }
    out
}

/// A `CHAP` frame's chapter, from its data.
fn chapter(data: &[u8], major: u8) -> Option<crate::Chapter> {
    let id_end = data.iter().position(|&b| b == 0)?;
    let times = data.get(id_end.checked_add(1)?..)?;
    let (start, rest) = times.split_first_chunk::<4>()?;
    let (end, rest) = rest.split_first_chunk::<4>()?;
    let subframes = rest.get(8..)?;
    let ms = |b: &[u8; 4]| u64::from(u32::from_be_bytes(*b)) * 1_000_000;
    let (start_ns, end_ns) = (ms(start), ms(end));
    let mut title = None;
    let mut at = 0;
    while let Some((id, flags, sub, next)) = frame(subframes, at, major) {
        at = next;
        if &id == b"TIT2" && title.is_none() {
            title = frame_data(sub, major, flags).and_then(|d| first_text(&d));
        }
    }
    // A frame of its own whose header is whole but whose data runs past the chapter's makes
    // the chapter bogus, and ffprobe leaves it out; padding, or less than a header, doesn't.
    let left = subframes.get(at..).unwrap_or_default();
    if left.len() >= 10 && left.first().is_some_and(|&b| b != 0) {
        return None;
    }
    Some(crate::Chapter {
        start_ns,
        end_ns: (end_ns >= start_ns).then_some(end_ns),
        title: title.filter(|t| !t.is_empty()),
    })
}

/// Where the frames start after any extended header.
fn extended_header(body: &[u8], major: u8, flags: u8) -> usize {
    if flags & 0x40 == 0 || major < 3 {
        return 0;
    }
    let Some(&[a, b, c, d]) = body.get(..4) else {
        return body.len();
    };
    let size = if major == 3 {
        // ID3v2.3's size leaves out its own four bytes.
        u32::from_be_bytes([a, b, c, d]).saturating_add(4)
    } else {
        syncsafe([a, b, c, d])
    };
    usize::try_from(size).unwrap_or(usize::MAX)
}

/// The frame at `at`: its ID (ID3v2.2's mapped to ID3v2.3's, or blank for one not read), its
/// flags, its data, and where the next starts. None at the padding or the end.
fn frame(body: &[u8], at: usize, major: u8) -> Option<([u8; 4], u16, &[u8], usize)> {
    let (id, flags, size, header) = if major == 2 {
        let &[i0, i1, i2, s0, s1, s2] = body.get(at..at.checked_add(6)?)? else {
            return None;
        };
        let id = SHORT
            .iter()
            .find(|(short, _)| **short == [i0, i1, i2])
            .map_or([i0, i1, i2, b' '], |(_, long)| **long);
        (id, 0, u32::from_be_bytes([0, s0, s1, s2]), 6)
    } else {
        let &[i0, i1, i2, i3, s0, s1, s2, s3, f0, f1] = body.get(at..at.checked_add(10)?)? else {
            return None;
        };
        let size = if major == 4 {
            syncsafe([s0, s1, s2, s3])
        } else {
            u32::from_be_bytes([s0, s1, s2, s3])
        };
        ([i0, i1, i2, i3], u16::from_be_bytes([f0, f1]), size, 10)
    };
    if id.first().is_none_or(|&b| b == 0) {
        return None;
    }
    let start = at.checked_add(header)?;
    let end = start.checked_add(usize::try_from(size).ok()?)?;
    Some((id, flags, body.get(start..end)?, end))
}

/// A frame's data, a grouping identity byte and (ID3v2.4) a data length indicator dropped and its
/// own unsynchronisation undone; None for one compressed or encrypted.
fn frame_data(data: &[u8], major: u8, flags: u16) -> Option<Vec<u8>> {
    match major {
        3 if flags & 0x00C0 != 0 => None,
        // A grouping identity byte comes before the data.
        3 if flags & 0x0020 != 0 => Some(data.get(1..)?.to_vec()),
        4 if flags & 0x000C != 0 => None,
        4 => {
            let data = if flags & 0x0040 != 0 {
                data.get(1..)?
            } else {
                data
            };
            let data = if flags & 0x0001 != 0 {
                data.get(4..)?
            } else {
                data
            };
            Some(if flags & 0x0002 != 0 {
                resync(data)
            } else {
                data.to_vec()
            })
        }
        _ => Some(data.to_vec()),
    }
}

/// Adds what frame `id` with `data` gives to `tags`.
fn read_frame(tags: &mut super::Gathered, id: &[u8; 4], data: &[u8]) {
    match id {
        b"TXXX" => {
            let mut strings = strings(data);
            if let (Some(name), Some(value)) = (strings.next(), strings.next()) {
                // Named for a frame, as ffmpeg writes those it has no frame for, it reads as
                // the frame would.
                let renamed = NAMES
                    .iter()
                    .find(|(frame, _)| frame.as_slice() == name.as_bytes())
                    .map(|(_, n)| *n)
                    .or((name == "USLT").then_some("lyrics"));
                tags.add(renamed.unwrap_or(&name), &value);
            }
        }
        b"COMM" | b"USLT" => {
            let Some((&encoding, rest)) = data.split_first() else {
                return;
            };
            let language = String::from_utf8_lossy(rest.get(..3).unwrap_or_default()).into_owned();
            let mut with = vec![encoding];
            with.extend_from_slice(rest.get(3..).unwrap_or_default());
            let mut strings = strings(&with);
            let (Some(description), Some(text)) = (strings.next(), strings.next()) else {
                return;
            };
            let name = match (id, description.is_empty()) {
                (b"COMM", true) => "comment".to_owned(),
                (b"COMM", false) => description,
                (_, true) => format!("lyrics-{language}"),
                // Lyrics with a description weren't observed.
                (_, false) => return,
            };
            tags.add(&name, &text);
        }
        b"TSSE" => {}
        [b'T', ..] => {
            let Some(value) = first_text(data) else {
                return;
            };
            let value = if id == b"TCON" { genre(&value) } else { value };
            match NAMES.iter().find(|(frame, _)| *frame == id) {
                Some((_, name)) => tags.add(name, &value),
                None if id.iter().all(u8::is_ascii_alphanumeric) => {
                    tags.add(&String::from_utf8_lossy(id), &value);
                }
                None => {}
            }
        }
        _ => {}
    }
}

/// A genre as ffmpeg reads it: an ID3v1 genre's number, bare or first in brackets, as its name.
fn genre(value: &str) -> String {
    let number = match value.strip_prefix('(') {
        Some(rest) => rest.split(')').next().unwrap_or(""),
        None => value,
    };
    number
        .parse::<usize>()
        .ok()
        .and_then(|n| GENRES.get(n))
        .map_or_else(|| value.to_owned(), |name| (*name).to_owned())
}

/// A text frame's first string.
fn first_text(data: &[u8]) -> Option<String> {
    strings(data).next()
}

/// The strings of a text frame's data, after its encoding byte: ISO-8859-1 (0), UTF-16 with a
/// byte order mark (1), UTF-16BE (2) or UTF-8 (3), each ended by a zero.
fn strings(data: &[u8]) -> impl Iterator<Item = String> + '_ {
    let (encoding, rest) = data.split_first().map_or((0, &[][..]), |(&e, r)| (e, r));
    let wide = encoding == 1 || encoding == 2;
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = rest.get(at..)?;
        if rest.is_empty() {
            return None;
        }
        let (text, used) = if wide {
            let end = rest
                .as_chunks::<2>()
                .0
                .iter()
                .position(|p| *p == [0, 0])
                .map_or(rest.len() / 2 * 2, |i| i * 2);
            (
                utf16(rest.get(..end).unwrap_or_default(), encoding == 2),
                end + 2,
            )
        } else {
            let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
            let bytes = rest.get(..end).unwrap_or_default();
            let text = match encoding {
                3 => String::from_utf8_lossy(bytes).into_owned(),
                _ => bytes.iter().map(|&b| char::from(b)).collect(),
            };
            (text, end + 1)
        };
        at += used;
        Some(text)
    })
}

/// UTF-16 text, big-endian where `big` says or its byte order mark does, else little-endian.
fn utf16(bytes: &[u8], big: bool) -> String {
    let (big, bytes) = match bytes {
        [0xFE, 0xFF, rest @ ..] => (true, rest),
        [0xFF, 0xFE, rest @ ..] => (false, rest),
        _ => (big, bytes),
    };
    let units = bytes.as_chunks::<2>().0.iter().map(|&pair| {
        if big {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        }
    });
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Undoes unsynchronisation: a zero byte after each 0xFF dropped.
fn resync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut after_ff = false;
    for &b in data {
        if !(after_ff && b == 0) {
            out.push(b);
        }
        after_ff = b == 0xFF;
    }
    out
}

/// A size of four bytes of seven bits each, most significant first.
fn syncsafe(b: [u8; 4]) -> u32 {
    b.iter().fold(0, |n, &x| (n << 7) | u32::from(x & 0x7F))
}

/// The pictures of a whole ID3v2 tag: its `APIC` frames (ID3v2.3 and 2.4: a text encoding, a
/// media type ended by a zero, a picture type, a description ended as its encoding ends
/// strings, then the picture) and ID3v2.2's `PIC` frames (a three-letter format in place of
/// the media type), each as its media type, description and size. A frame cut short ends the
/// reading.
pub(super) fn pictures(tag: &[u8]) -> Vec<super::pictures::Picture> {
    let mut out = Vec::new();
    let Some(&[_, _, _, major, _, flags, a, b, c, d]) = tag.get(..10) else {
        return out;
    };
    if major == 2 && flags & 0x40 != 0 {
        return out;
    }
    let size = usize::try_from(syncsafe([a, b, c, d])).unwrap_or(usize::MAX);
    let body = tag.get(10..).unwrap_or_default();
    let body = body.get(..size.min(body.len())).unwrap_or_default();
    let whole = if major < 4 && flags & 0x80 != 0 {
        resync(body)
    } else {
        body.to_vec()
    };
    let mut at = extended_header(&whole, major, flags);
    while let Some((id, frame_flags, data, next)) = frame(&whole, at, major) {
        at = next;
        let short = major == 2 && id == *b"PIC ";
        if &id != b"APIC" && !short {
            continue;
        }
        if let Some(picture) = frame_data(data, major, frame_flags).and_then(|d| picture(&d, short))
        {
            out.push(picture);
        }
    }
    out
}

/// A picture frame's media type, description and size, from its data.
fn picture(data: &[u8], short: bool) -> Option<super::pictures::Picture> {
    let (&encoding, rest) = data.split_first()?;
    let (media_type, rest) = if short {
        let (format, rest) = rest.split_first_chunk::<3>()?;
        let media_type = match format.to_ascii_uppercase().as_slice() {
            b"JPG" => "image/jpeg".to_owned(),
            b"PNG" => "image/png".to_owned(),
            other => String::from_utf8_lossy(other).into_owned(),
        };
        (media_type, rest)
    } else {
        let end = rest.iter().position(|&b| b == 0)?;
        let media_type = String::from_utf8_lossy(rest.get(..end)?).into_owned();
        (media_type, rest.get(end.checked_add(1)?..)?)
    };
    // The picture type, then the description.
    let rest = rest.get(1..)?;
    let wide = encoding == 1 || encoding == 2;
    let end = if wide {
        rest.as_chunks::<2>().0.iter().position(|p| *p == [0, 0])? * 2 + 2
    } else {
        rest.iter().position(|&b| b == 0)? + 1
    };
    let text = [&[encoding][..], rest.get(..end)?].concat();
    let description = first_text(&text).unwrap_or_default();
    let size = u64::try_from(rest.len().checked_sub(end)?).ok()?;
    Some(super::pictures::Picture {
        media_type,
        description,
        size,
    })
}
