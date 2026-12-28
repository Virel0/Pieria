//! Telling text from other bytes, and what a text is by how it starts.

use std::borrow::Cow;

use pieria_subs::Format;

use crate::kind::Kind;

/// The kind of text file `head`, a file's first bytes, starts; `None` where it isn't text.
pub(crate) fn kind(head: &[u8]) -> Option<Kind> {
    let text = decode(head)?;
    let start = text.trim_start();
    let begins = |sign: &str| {
        start
            .get(..sign.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(sign))
    };
    // The kernel reads a script's interpreter from the file's very first bytes.
    if head.starts_with(b"#!") {
        return Some(Kind::Script);
    }
    let scripts = [
        "@echo off",
        "<?php",
        "<script",
        "<job",
        "Windows Registry Editor Version",
        "REGEDIT4",
    ];
    if scripts.iter().any(|s| begins(s)) {
        return Some(Kind::Script);
    }
    if begins("[InternetShortcut]") {
        return Some(Kind::InternetShortcut);
    }
    if begins("[Desktop Entry]") {
        return Some(Kind::DesktopEntry);
    }
    if begins("<") {
        return Some(markup(start));
    }
    Some(match pieria_subs::format(head) {
        Some(Format::SubRip) => Kind::SubRip,
        Some(Format::Ass) => Kind::Ass,
        Some(Format::WebVtt) => Kind::WebVtt,
        None => Kind::Text,
    })
}

/// What a text in tags is, by its first element.
fn markup(text: &str) -> Kind {
    let mut rest = text;
    // An XML declaration, comments and a document type come before it.
    while let Some(tag) = rest.trim_start().strip_prefix('<') {
        let end = if tag.starts_with("!--") { "-->" } else { ">" };
        if tag.starts_with(['?', '!']) {
            let html = tag
                .get(..13)
                .is_some_and(|t| t.eq_ignore_ascii_case("!doctype html"));
            match tag.split_once(end) {
                _ if html => return Kind::Html,
                Some((_, after)) => rest = after,
                None => return Kind::Text,
            }
            continue;
        }
        let name = tag
            .split(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))
            .next();
        return match name.unwrap_or_default().to_ascii_lowercase().as_str() {
            "html" => Kind::Html,
            "svg" => Kind::Svg,
            "fictionbook" => Kind::FictionBook,
            "plist" if tag.contains("<key>URL</key>") => Kind::WebLocation,
            _ => Kind::Text,
        };
    }
    Kind::Text
}

/// `data` as text: UTF-16 after its byte-order mark, UTF-8, or another encoding that keeps
/// ASCII, whose other characters are replaced.
pub(crate) fn lossy(data: &[u8]) -> Cow<'_, str> {
    match data {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes).into(),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes).into(),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest),
        _ => String::from_utf8_lossy(data),
    }
}

/// `head` as [`lossy`] text; `None` where it holds bytes text doesn't.
fn decode(head: &[u8]) -> Option<Cow<'_, str>> {
    let text = lossy(head);
    let control = |c: char| c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0C');
    if text.is_empty() || text.contains(control) {
        return None;
    }
    // Half a kilobyte of other data always holds bytes refused above; less may not, but isn't
    // mostly ASCII either.
    let replaced = text
        .chars()
        .filter(|c| *c == char::REPLACEMENT_CHARACTER)
        .count();
    (head.len() >= 512 || replaced.saturating_mul(4) < head.len()).then_some(text)
}

fn utf16(data: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units = data.as_chunks::<2>().0.iter().map(|&pair| unit(pair));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

#[cfg(test)]
mod tests;
