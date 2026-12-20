//! Vorbis comments (Vorbis I specification, 5; RFC 9639, 8.6): a vendor string, then fields of
//! `NAME=value`, each length a 32-bit little-endian number. Names are taken as ffmpeg takes
//! them (`docs/observations/tag-copying.md`): `ALBUMARTIST`, `TRACKNUMBER`, `DISCNUMBER`,
//! `DESCRIPTION` and `COMMENT` as `album_artist`, `track`, `disc` and `comment`, any other as
//! the file writes it, a name given twice once with its values joined by `;`.

/// FLAC's metadata block type for Vorbis comments (RFC 9639, 8.1).
pub(super) const FLAC_BLOCK: u8 = 4;

/// Names ffmpeg reads as others, letter case aside.
const RENAMED: [(&str, &str); 5] = [
    ("ALBUMARTIST", "album_artist"),
    ("TRACKNUMBER", "track"),
    ("DISCNUMBER", "disc"),
    ("DESCRIPTION", "comment"),
    ("COMMENT", "comment"),
];

/// Fields that aren't tags: the encoder's name, which a writer puts its own in place of; a
/// picture, which ffmpeg reads as a stream; and a channel mask, which it reads as the layout.
const LEFT_OUT: [&str; 3] = [
    "ENCODER",
    "METADATA_BLOCK_PICTURE",
    "WAVEFORMATEXTENSIBLE_CHANNEL_MASK",
];

/// The tags in a comment block's contents. Fields after one cut short, or without a `=`, are
/// left out.
pub(super) fn comments(data: &[u8]) -> Vec<(String, String)> {
    let mut tags = super::Gathered::default();
    for (name, value) in fields(data) {
        if LEFT_OUT.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let name = RENAMED
            .iter()
            .find(|(from, _)| from.eq_ignore_ascii_case(&name))
            .map_or(name.as_str(), |(_, to)| to);
        tags.add(name, &value);
    }
    tags.into_vec()
}

/// A comment block's fields as it holds them, in its order, none renamed, left out or joined.
/// Fields after one cut short, or without a `=`, are left out.
pub(super) fn fields(data: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut at = 0usize;
    let next = |at: &mut usize| -> Option<&[u8]> {
        let len = u32::from_le_bytes(data.get(*at..at.checked_add(4)?)?.try_into().ok()?);
        let start = at.checked_add(4)?;
        let end = start.checked_add(usize::try_from(len).ok()?)?;
        *at = end;
        data.get(start..end)
    };
    if next(&mut at).is_none() {
        return out;
    }
    let Some(count) = data
        .get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
    else {
        return out;
    };
    at += 4;
    for _ in 0..count {
        let Some(field) = next(&mut at) else {
            break;
        };
        let field = String::from_utf8_lossy(field);
        let Some((name, value)) = field.split_once('=') else {
            continue;
        };
        out.push((name.to_owned(), value.to_owned()));
    }
    out
}

/// The tags of an Ogg stream's packet, if it is a comment header: Vorbis's (type 3, `vorbis`,
/// then the comments), Opus's (`OpusTags`, then the comments), or, for a FLAC stream (`flac`),
/// a metadata block of Vorbis comments; `parse` reads the comments.
pub(super) fn header_comments(
    packet: &[u8],
    flac: bool,
    parse: Parse,
) -> Option<Vec<(String, String)>> {
    if let Some(rest) = packet.strip_prefix(b"\x03vorbis") {
        return Some(parse(rest));
    }
    if let Some(rest) = packet.strip_prefix(b"OpusTags") {
        return Some(parse(rest));
    }
    match packet {
        [kind, _, _, _, rest @ ..] if flac && kind & 0x7F == FLAC_BLOCK => Some(parse(rest)),
        _ => None,
    }
}

/// How a comment block is read: as tags ([`comments`]) or as its fields ([`fields`]).
pub(super) type Parse = fn(&[u8]) -> Vec<(String, String)>;
