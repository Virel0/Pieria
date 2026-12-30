//! The `INFO` list, a file's title and the rest said about it, as Microsoft and IBM's Multimedia
//! Programming Interface and Data Specifications 1.0 describes it: a chunk each, text that ends at
//! a zero byte.

use crate::riff::{FourCc, chunks};

/// The texts in `bytes`, an `INFO` list's data after its type, in the file's order, up to its end
/// or the first chunk cut short: each by its chunk's code, its letters in upper case, without the
/// spaces around it. The document gives text no character set: it's UTF-8 where it can be, as
/// ffmpeg writes it, else Latin-1.
pub(crate) fn texts(bytes: &[u8]) -> Vec<(FourCc, String)> {
    chunks(bytes, 0)
        .map_while(Result::ok)
        .map(|(header, data)| {
            let text = data.split(|&b| b == 0).next().unwrap_or_default();
            let text = std::str::from_utf8(text).map_or_else(
                |_| text.iter().map(|&b| char::from(b)).collect(),
                str::to_owned,
            );
            (
                header.id.map(|b| b.to_ascii_uppercase()),
                text.trim().to_owned(),
            )
        })
        .collect()
}
