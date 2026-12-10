//! The tags a host gives, as ffmpeg's `ipod` muxer writes the metadata of the same names
//! (`docs/observations/m4a-writing.md`): in its order, text as it is, a track or disc number
//! with its total after a slash, a flag as a number; names it doesn't write, and numbers it
//! can't read, left out. The encoder tag is always Pieria.

use pieria_fmp4::Tag;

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
        let Some(value) = value else {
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
    fn positions_read_as_far_as_they_can() {
        assert_eq!(position("4"), Some((4, 0)));
        assert_eq!(position(" 7/ 9"), Some((7, 9)));
        assert_eq!(position("2/x"), Some((2, 0)));
        assert_eq!(position("/3"), None);
        assert_eq!(position("70000"), None);
    }
}
