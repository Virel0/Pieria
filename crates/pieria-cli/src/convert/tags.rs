//! The tags a host gives, as ffmpeg's `ipod` muxer writes the metadata of the same names
//! (`docs/observations/m4a-writing.md`): in its order, text as it is, a track or disc number
//! with its total after a slash, a flag as a number; names it doesn't write, and numbers it
//! can't read, left out, as is an empty text. The encoder tag is always Pieria. [`Given`] gathers a command's tags:
//! with `--copy-tags`, the source's, as `pieria_probe::tags` reads them (ffmpeg's
//! `-map_metadata 0`), then those given with `--tag`, which win for the same name.

use std::collections::HashMap;

use pieria_core::{Limits, Source};
use pieria_fmp4::Tag;

use crate::{Failure, failure};

/// The tags a conversion was given: whether to copy the source's, and those named one by one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Given {
    /// Whether `--copy-tags` was given.
    pub(crate) copy: bool,
    /// Each `--tag`'s name and value, in order.
    pub(crate) tags: Vec<(String, String)>,
}

impl Given {
    /// The source's tags if asked, then the ones given, in order: where a name comes twice, the
    /// last counts.
    pub(crate) fn with_source<S: Source + ?Sized>(
        &self,
        source: &S,
        limits: &Limits,
    ) -> Result<Vec<(String, String)>, Failure> {
        let mut all = if self.copy {
            pieria_probe::tags::read(source, limits).map_err(failure)?
        } else {
            Vec::new()
        };
        all.extend(self.tags.iter().cloned());
        Ok(all)
    }
}

/// `given` tags, each name (letter case aside) once, at its first place with its last value.
pub(crate) fn last_wins(given: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (name, value) in given {
        match at.get(&name.to_lowercase()).and_then(|&i| out.get_mut(i)) {
            Some((_, v)) => v.clone_from(value),
            None => {
                at.insert(name.to_lowercase(), out.len());
                out.push((name.clone(), value.clone()));
            }
        }
    }
    out
}

/// The names ffmpeg's FLAC muxer writes as others in Vorbis comments.
const VORBIS: [(&str, &str); 4] = [
    ("album_artist", "ALBUMARTIST"),
    ("track", "TRACKNUMBER"),
    ("disc", "DISCNUMBER"),
    ("comment", "DESCRIPTION"),
];

/// `given` tags as a FLAC file's Vorbis comments (`docs/observations/tag-copying.md`): each name
/// once, at its first place with its last value, in capitals, with ffmpeg's renamings; the
/// encoder `Pieria`, last. A name a Vorbis comment can't hold (outside ASCII from space to `}`,
/// or with `=`) is left out.
pub(crate) fn vorbis_names(given: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // Each name's place in `out`: a tag of many names stays quick.
    let mut at: HashMap<String, usize> = HashMap::new();
    for (name, value) in given {
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|b| (0x20..=0x7D).contains(&b) && b != b'=');
        if !valid || name.eq_ignore_ascii_case("encoder") {
            continue;
        }
        let name = VORBIS
            .iter()
            .find(|(from, _)| from.eq_ignore_ascii_case(name))
            .map_or_else(|| name.to_ascii_uppercase(), |(_, to)| (*to).to_owned());
        match at.get(&name).and_then(|&i| out.get_mut(i)) {
            Some((_, v)) => v.clone_from(value),
            None => {
                at.insert(name.clone(), out.len());
                out.push((name, value.clone()));
            }
        }
    }
    out.push(("ENCODER".to_owned(), "Pieria".to_owned()));
    out
}

/// The names taken, in the order ffmpeg writes them, with their boxes.
const NAMES: [(&str, [u8; 4]); 16] = [
    ("title", *b"\xA9nam"),
    ("artist", *b"\xA9ART"),
    ("album_artist", *b"aART"),
    ("composer", *b"\xA9wrt"),
    ("album", *b"\xA9alb"),
    ("date", *b"\xA9day"),
    ("encoder", *b"\xA9too"),
    ("comment", *b"\xA9cmt"),
    ("genre", *b"\xA9gen"),
    ("copyright", *b"cprt"),
    ("grouping", *b"\xA9grp"),
    ("lyrics", *b"\xA9lyr"),
    ("gapless_playback", *b"pgap"),
    ("compilation", *b"cpil"),
    ("track", *b"trkn"),
    ("disc", *b"disk"),
];

/// The tags for `given` names and values; the last value given for a name counts.
pub(crate) fn tags(given: &[(String, String)]) -> Vec<Tag> {
    let mut out = Vec::new();
    for (name, kind) in NAMES {
        let value = if name == "encoder" {
            Some("Pieria")
        } else {
            given
                .iter()
                .rev()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        // An empty text would have a player show nothing, not the file's name.
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            continue;
        };
        let tag = match &kind {
            b"trkn" | b"disk" => position(value).map(|(n, total)| Tag::Position(kind, n, total)),
            b"pgap" | b"cpil" => Some(Tag::Flag(kind, leading_number(value).unwrap_or(0) != 0)),
            _ => Some(Tag::Text(kind, value.to_owned())),
        };
        out.extend(tag);
    }
    out
}

/// A number and its total from `N` or `N/T`, the total 0 where not given; none without a
/// number first.
fn position(value: &str) -> Option<(u16, u16)> {
    let (number, total) = value.split_once('/').unwrap_or((value, ""));
    let number = u16::try_from(leading_number(number)?).ok()?;
    let total = leading_number(total).and_then(|t| u16::try_from(t).ok());
    Some((number, total.unwrap_or(0)))
}

/// The number `text` starts with, after any spaces, as C's `atoi` reads it.
fn leading_number(text: &str) -> Option<u64> {
    let digits: String = text
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn tags_come_in_ffmpegs_order_and_forms() {
        let tags = tags(&given(&[
            ("track", "3/12"),
            ("TITLE", "Tone"),
            ("compilation", "yes"),
            ("disc", "x"),
            ("replaygain_track_gain", "-3 dB"),
            ("encoder", "something"),
            ("gapless_playback", "1"),
        ]));
        assert_eq!(
            tags,
            [
                Tag::Text(*b"\xA9nam", "Tone".into()),
                Tag::Text(*b"\xA9too", "Pieria".into()),
                Tag::Flag(*b"pgap", true),
                Tag::Flag(*b"cpil", false),
                Tag::Position(*b"trkn", 3, 12),
            ]
        );
    }

    #[test]
    fn an_empty_text_is_left_out() {
        let tags = tags(&given(&[("title", "Tone"), ("title", ""), ("album", "")]));
        assert_eq!(tags, [Tag::Text(*b"\xA9too", "Pieria".into())]);
    }

    #[test]
    fn positions_read_as_far_as_they_can() {
        assert_eq!(position("4"), Some((4, 0)));
        assert_eq!(position(" 7/ 9"), Some((7, 9)));
        assert_eq!(position("2/x"), Some((2, 0)));
        assert_eq!(position("/3"), None);
        assert_eq!(position("70000"), None);
    }

    /// `n` names, each given twice.
    fn twice(n: usize) -> Vec<(String, String)> {
        (0..2 * n)
            .map(|i| (format!("NAME{}", i % n), i.to_string()))
            .collect()
    }

    #[test]
    fn many_names_take_time_in_proportion() {
        // Kept once each, last value; eight times the names take about eight times as long,
        // where quadratic merging would take 64 times (it took 25 s for 100,000). The bound sits
        // halfway, so a busy machine slowing one side still can't pass quadratic merging.
        let names = vorbis_names(&twice(100_000));
        assert_eq!(names.len(), 100_001);
        assert_eq!(names[5], ("NAME5".to_owned(), "100005".to_owned()));
        let (small, large) = (twice(10_000), twice(80_000));
        let ratio = shortest(|| drop(vorbis_names(&large))).as_secs_f64()
            / shortest(|| drop(vorbis_names(&small))).as_secs_f64();
        assert!(ratio < 32.0, "{ratio}");
    }
    /// The shortest of five runs of `f`.
    fn shortest(mut f: impl FnMut()) -> std::time::Duration {
        (0..5)
            .map(|_| {
                let started = std::time::Instant::now();
                f();
                started.elapsed()
            })
            .min()
            .unwrap_or_default()
    }
}
