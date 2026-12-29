//! An AVI file's tags, named as ffprobe names them (`docs/observations/avi.md`).

use pieria_core::{Error, Limits, Source};

/// The tags of the AVI file in `source`, in the file's order, one of a name already given taking
/// the place of the earlier.
pub(super) fn tags<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
) -> Result<Vec<(String, String)>, Error> {
    let texts = pieria_avi::read(source, limits)?.info;
    let tags = texts
        .into_iter()
        // The encoder's own name, which isn't a tag.
        .filter(|(code, _)| code != b"ISFT")
        .map(|(code, text)| (named(&code), text));
    Ok(super::last_of_each(tags.collect()))
}

/// The name ffprobe gives the text of `code`.
fn named(code: &[u8; 4]) -> String {
    let name = match code {
        b"IART" => "artist",
        b"ICMT" => "comment",
        b"ICOP" => "copyright",
        b"ICRD" => "date",
        b"IGNR" => "genre",
        b"ILNG" => "language",
        b"INAM" => "title",
        b"IPRD" => "product",
        b"IPRT" | b"ITRK" => "track",
        b"ISBJ" => "subject",
        b"ISMP" => "timecode",
        b"ITCH" => "encoded_by",
        other => return String::from_utf8_lossy(other).into_owned(),
    };
    name.to_owned()
}
