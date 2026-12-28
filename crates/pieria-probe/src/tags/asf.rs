//! An ASF file's tags, named as ffprobe names them (`docs/observations/asf.md`).

use pieria_core::{Error, Limits, Source};

/// The tags of the ASF file in `source`, in the file's order, one of a name already given taking
/// the place of the earlier.
pub(super) fn tags<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
) -> Result<Vec<(String, String)>, Error> {
    // Such as a file that isn't ASF past its first bytes.
    let mut head = [0; 16];
    if super::read_up_to(source, 0, &mut head)? < head.len() || !pieria_asf::is_asf(&head) {
        return Ok(Vec::new());
    }
    let mut tags: Vec<(String, String)> = Vec::new();
    for (name, value) in pieria_asf::read(source, limits)?.tags {
        // The encoder's own name, which isn't a tag.
        if name == "WM/EncodingSettings" {
            continue;
        }
        tags.push((named(&name).to_owned(), value));
    }
    // The last of a name is the one kept.
    let mut seen = std::collections::HashSet::new();
    tags.reverse();
    tags.retain(|(name, _)| seen.insert(name.to_lowercase()));
    tags.reverse();
    Ok(tags)
}

/// The name ffprobe gives the tag the file calls `name`.
fn named(name: &str) -> &str {
    match name {
        "Author" | "author" => "artist",
        "Description" | "description" => "comment",
        "WM/AlbumArtist" => "album_artist",
        "WM/AlbumTitle" => "album",
        "WM/Composer" => "composer",
        "WM/EncodedBy" => "encoded_by",
        "WM/Genre" => "genre",
        "WM/Language" => "language",
        "WM/PartOfSet" | "WM/PartofSet" => "disc",
        "WM/Publisher" => "publisher",
        "WM/TrackNumber" => "track",
        other => other,
    }
}
