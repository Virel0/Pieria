//! A subtitle file's text, line by line: UTF-8, with or without its byte-order mark, or UTF-16
//! after one. A line that isn't valid UTF-8 is kept, with its bad bytes replaced, and marked so
//! the event it belongs to can be left out, as a player reading UTF-8 would have to.

use std::borrow::Cow;

use pieria_core::{Error, Limits};

/// One line of a file, without its line ending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line<'a> {
    /// Its text, with any bytes that aren't UTF-8 replaced by U+FFFD.
    pub(crate) text: Cow<'a, str>,
    /// Whether its bytes were valid UTF-8.
    pub(crate) valid: bool,
}

impl<'a> Line<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self {
                text: Cow::Borrowed(text),
                valid: true,
            },
            Err(_) => Self {
                text: String::from_utf8_lossy(bytes),
                valid: false,
            },
        }
    }
}

/// The file's text as UTF-8 bytes: without a UTF-8 byte-order mark, and converted from UTF-16
/// when it starts with one of UTF-16's (unpaired surrogates become U+FFFD).
pub(crate) fn decode(data: &[u8]) -> Cow<'_, [u8]> {
    match data {
        [0xEF, 0xBB, 0xBF, rest @ ..] => Cow::Borrowed(rest),
        [0xFF, 0xFE, rest @ ..] => Cow::Owned(utf16(rest, u16::from_le_bytes)),
        [0xFE, 0xFF, rest @ ..] => Cow::Owned(utf16(rest, u16::from_be_bytes)),
        _ => Cow::Borrowed(data),
    }
}

fn utf16(data: &[u8], unit: fn([u8; 2]) -> u16) -> Vec<u8> {
    let units = data.as_chunks::<2>().0.iter().map(|&pair| unit(pair));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect::<String>()
        .into_bytes()
}

/// The lines of `data`, ended by LF, CR LF or a lone CR, within `limits`' count of entries.
pub(crate) fn split<'a>(data: &'a [u8], limits: &Limits) -> Result<Vec<Line<'a>>, Error> {
    let mut lines = Vec::new();
    let mut rest = data;
    let mut at: u64 = 0;
    while !rest.is_empty() {
        let end = rest
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
            .unwrap_or(rest.len());
        let (line, after) = rest.split_at(end);
        let ending = match after {
            [b'\r', b'\n', ..] => 2,
            [] => 0,
            _ => 1,
        };
        limits.elements(count(lines.len()).saturating_add(1), at)?;
        lines.push(Line::new(line));
        at = at.saturating_add(count(end + ending));
        rest = after.get(ending..).unwrap_or_default();
    }
    Ok(lines)
}

/// A count as a `u64`, for the limits.
pub(crate) fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(data: &[u8]) -> Vec<(String, bool)> {
        split(&decode(data), &Limits::default())
            .unwrap()
            .into_iter()
            .map(|l| (l.text.into_owned(), l.valid))
            .collect()
    }

    #[test]
    fn splits_on_every_line_ending() {
        let ok = |s: &str| (s.to_owned(), true);
        assert_eq!(
            texts(b"a\nb\r\nc\rd\n\ne"),
            vec![ok("a"), ok("b"), ok("c"), ok("d"), ok(""), ok("e")]
        );
        assert_eq!(texts(b"\xEF\xBB\xBFbom\n"), vec![ok("bom")]);
        assert!(texts(b"").is_empty());
    }

    #[test]
    fn reads_utf16_after_its_mark_and_flags_bad_utf8() {
        let le: Vec<u8> = "\u{FEFF}Café\n♫"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(texts(&le), vec![("Café".into(), true), ("♫".into(), true)]);
        let be: Vec<u8> = "\u{FEFF}Hi"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert_eq!(texts(&be), vec![("Hi".into(), true)]);
        assert_eq!(
            texts(b"Caf\xE9\nok"),
            vec![("Caf\u{FFFD}".into(), false), ("ok".into(), true)]
        );
    }

    #[test]
    fn stops_at_the_limit_on_lines() {
        let limits = Limits {
            max_elements: 2,
            ..Limits::default()
        };
        assert!(split(b"a\nb", &limits).is_ok());
        assert!(split(b"a\nb\nc", &limits).is_err());
    }
}
