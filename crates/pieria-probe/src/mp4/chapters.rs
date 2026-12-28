//! A chapter list, as Apple's QuickTime File Format describes it ("Chapter lists"): a text
//! track that an enabled track refers to by a `chap` reference, with one sample per chapter
//! starting where the chapter does. Each sample is a 16-bit length and that many bytes of text
//! ("Text sample data"), which may be followed by atoms that aren't read.

use pieria_core::{Error, Limits, Source};
use pieria_mp4::{Movie, Track};

use super::first::held;
use crate::report::Chapter;

/// The most bytes of a chapter's sample read: its length and a title far longer than any
/// chapter's.
const MAX_SAMPLE: u32 = 4096;

/// The chapter list's text track: the first text track that the first enabled track with a
/// `chap` reference refers to.
pub(super) fn chapter_track(movie: &Movie) -> Option<&Track> {
    let ids = movie
        .tracks
        .iter()
        .filter(|t| t.enabled)
        .flat_map(|t| &t.references)
        .find(|r| &r.kind.bytes() == b"chap")?;
    ids.tracks.iter().find_map(|&id| {
        movie
            .tracks
            .iter()
            .find(|t| t.id == id && id != 0 && &t.handler.bytes() == b"text")
    })
}

/// The chapters in `track`: each starts at its sample's time and ends where the next starts,
/// the last where the track's media ends. Times are the media's, before any edit list.
pub(super) fn chapters<S: Source + ?Sized>(
    source: &S,
    track: &Track,
    limits: &Limits,
) -> Result<Vec<Chapter>, Error> {
    let ns = |ticks: u64| {
        u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(track.timescale.max(1)))
            .unwrap_or(u64::MAX)
    };
    let mut chapters: Vec<Chapter> = Vec::new();
    for sample in pieria_mp4::samples(&track.sample_tables)? {
        let sample = sample?;
        limits.elements(
            u64::try_from(chapters.len())
                .unwrap_or(u64::MAX)
                .saturating_add(1),
            sample.offset,
        )?;
        // A file cut short says when its last chapters start, but no longer holds their titles.
        let size = sample.size.min(MAX_SAMPLE);
        let data = held(source, (sample.offset, size), limits)?.unwrap_or_default();
        let start_ns = ns(sample.decode_time);
        if let Some(last) = chapters.last_mut() {
            last.end_ns = Some(start_ns);
        }
        chapters.push(Chapter {
            start_ns,
            end_ns: None,
            title: title(&data),
        });
    }
    if let Some(last) = chapters.last_mut() {
        last.end_ns = Some(ns(track.media_duration)).filter(|end| *end >= last.start_ns);
    }
    Ok(chapters)
}

/// The chapters of Nero's chapter list, a `chpl` atom in the movie's user data, as observed
/// (`docs/observations/mp4-nero-chapters.md`), for files without a QuickTime chapter list: a
/// version byte, three bytes of flags, four more bytes in version 1, a count of one byte, then
/// each chapter's start in units of 100 ns (eight bytes), its title's length (one byte) and its
/// title in UTF-8. Each ends where the next starts, the last where the movie does
/// (`duration_ns`). A list cut short gives the chapters before the cut.
pub(super) fn nero<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    duration_ns: Option<u64>,
) -> Result<Vec<Chapter>, Error> {
    let Some(atom) = pieria_mp4::user_data(source, limits, b"chpl")? else {
        return Ok(Vec::new());
    };
    let Some((&version, rest)) = atom.split_first() else {
        return Ok(Vec::new());
    };
    let skip = if version == 1 { 7 } else { 3 };
    let Some((&count, mut rest)) = rest.get(skip..).and_then(<[u8]>::split_first) else {
        return Ok(Vec::new());
    };
    limits.elements(u64::from(count), 0)?;
    let mut starts = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let Some((start, after)) = rest.split_first_chunk::<8>() else {
            break;
        };
        let Some((&len, after)) = after.split_first() else {
            break;
        };
        let Some((text, after)) = after.split_at_checked(usize::from(len)) else {
            break;
        };
        rest = after;
        let start_ns = u64::from_be_bytes(*start).saturating_mul(100);
        let title = String::from_utf8(text.to_vec())
            .ok()
            .filter(|t| !t.is_empty());
        starts.push((start_ns, title));
    }
    let ends = starts
        .iter()
        .skip(1)
        .map(|(start, _)| Some(*start))
        .chain([duration_ns]);
    Ok(starts
        .iter()
        .zip(ends)
        .map(|((start_ns, title), end_ns)| Chapter {
            start_ns: *start_ns,
            end_ns: end_ns.filter(|end| end >= start_ns),
            title: title.clone(),
        })
        .collect())
}

/// A text sample's text, as a title: UTF-16 after a big-endian byte order mark, else UTF-8,
/// as Apple's language codes page says Unicode text is stored. None if it's empty, cut short,
/// or not valid in its encoding.
fn title(sample: &[u8]) -> Option<String> {
    let (length, rest) = sample.split_first_chunk::<2>()?;
    let text = rest.get(..usize::from(u16::from_be_bytes(*length)))?;
    let title = match text {
        [0xFE, 0xFF, utf16 @ ..] => {
            let units: Vec<u16> = utf16
                .chunks(2)
                .map(|c| match c {
                    [hi, lo] => Some(u16::from_be_bytes([*hi, *lo])),
                    _ => None,
                })
                .collect::<Option<_>>()?;
            String::from_utf16(&units).ok()?
        }
        _ => std::str::from_utf8(text).ok()?.to_owned(),
    };
    Some(title).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_titles_in_utf8_and_utf16() {
        assert_eq!(title(b"\0\x07Opening").as_deref(), Some("Opening"));
        // Atoms after the text aren't part of it.
        let sample = [
            b"\0\x03Fin".as_slice(),
            &[0, 0, 0, 12],
            b"encd",
            &[0, 0, 1, 0],
        ]
        .concat();
        assert_eq!(title(&sample).as_deref(), Some("Fin"));
        assert_eq!(title("\0\x05Café".as_bytes()).as_deref(), Some("Café"));
        let utf16 = [&[0, 8, 0xFE, 0xFF][..], &[0, b'H', 0, b'i', 0x26, 0x6B]].concat();
        assert_eq!(title(&utf16).as_deref(), Some("Hi\u{266B}"));
    }

    #[test]
    fn leaves_bad_or_empty_titles_out() {
        assert_eq!(title(b"\0\0"), None);
        assert_eq!(title(b"\0\x09Too short"[..8].as_ref()), None);
        assert_eq!(title(b"\0\x02\xFF\xFE"), None);
        assert_eq!(title(&[0, 3, 0xFE, 0xFF, 0]), None);
        assert_eq!(title(b"\0"), None);
    }
}
