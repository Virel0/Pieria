//! An ID3v1 tag (id3.org's ID3v1 and ID3v1.1 descriptions): the file's last 128 bytes, `TAG` and
//! fields of fixed lengths, named as ffmpeg names them
//! (`docs/observations/wav-aiff-wavpack-tags.md`).

use pieria_core::{Error, Source};

use super::id3::genre_name;
use super::read_up_to;
use super::text::text;

/// The tag's length.
pub(super) const LENGTH: usize = 128;

/// The tags of the ID3v1 tag that ends `source`, fields left empty left out; none for a file
/// without one.
pub(super) fn tags<S: Source + ?Sized>(source: &S) -> Result<Vec<(String, String)>, Error> {
    let mut tag = [0u8; LENGTH];
    let start = source.size().and_then(|n| n.checked_sub(LENGTH as u64));
    let Some(at) = start else {
        return Ok(Vec::new());
    };
    if read_up_to(source, at, &mut tag)? < LENGTH || !tag.starts_with(b"TAG") {
        return Ok(Vec::new());
    }
    let field = |from: usize, len: usize| {
        let text = text(tag.get(from..from + len).unwrap_or_default());
        text.trim_end().to_owned()
    };
    // ID3v1.1 puts the track in the comment's last byte, after a zero.
    let track = match tag {
        [.., 0, track, _] if track != 0 => track.to_string(),
        _ => String::new(),
    };
    let genre = tag.last().and_then(|&n| genre_name(usize::from(n)));
    let tags = [
        ("title", field(3, 30)),
        ("artist", field(33, 30)),
        ("album", field(63, 30)),
        ("date", field(93, 4)),
        ("comment", field(97, if track.is_empty() { 30 } else { 28 })),
        ("track", track),
        ("genre", genre.unwrap_or_default().to_owned()),
    ];
    Ok(tags
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| (name.to_owned(), value))
        .collect())
}

#[cfg(test)]
mod tests;
