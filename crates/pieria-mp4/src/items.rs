//! The movie's metadata items, as Apple's iTunes-style metadata holds them: in the movie's user
//! data, a `meta` atom (with four bytes of version and flags first, as ISO's full atoms have,
//! or without), its `ilst` atom, and in that one atom per item, named by its type (`©nam` for
//! the title, `trkn` for the track) or, for a `----` item, by its `mean` and `name` atoms; each
//! holding a `data` atom of a type code, a locale and the value. Laid out as Apple's QuickTime
//! File Format describes its metadata and as `docs/observations/tag-copying.md` records of files
//! written by ffmpeg and Apple's encoder.

use pieria_core::{Error, Limits, Source};

use crate::atom::{children, read_body};
use crate::movie::top_level;

/// One metadata item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The item's atom type, such as `*b"\xA9nam"`; `*b"----"` for a named one.
    pub kind: [u8; 4],
    /// A `----` item's `mean` and `name`, such as `com.apple.iTunes` and `replaygain_track_gain`.
    pub named: Option<(String, String)>,
    /// The `data` atom's type code: 1 UTF-8 text, 0 binary, 21 a signed integer, and others.
    pub data_type: u32,
    /// The value, after the `data` atom's type and locale.
    pub data: Vec<u8>,
}

/// The metadata items of the MP4 or QuickTime file in `source`, in the file's order, within
/// `limits`: none for a file without them. An item without a `data` atom is left out, and only
/// its first `data` atom is read.
pub fn items<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Vec<Item>, Error> {
    let (_, moov) = top_level(source, limits)?;
    let Some(moov) = moov else {
        return Ok(Vec::new());
    };
    let body = read_body(source, &moov, limits)?;
    let mut out = Vec::new();
    for udta in children(&body, moov.data_at).map_while(Result::ok) {
        if &udta.kind != b"udta" {
            continue;
        }
        let Some((meta, meta_at)) = child(udta.body, udta.at.saturating_add(8), b"meta") else {
            continue;
        };
        let (atoms, atoms_at) = match meta {
            [0, 0, 0, 0, rest @ ..] => (rest, meta_at.saturating_add(4)),
            _ => (meta, meta_at),
        };
        let Some((ilst, ilst_at)) = child(atoms, atoms_at, b"ilst") else {
            continue;
        };
        for item in children(ilst, ilst_at).map_while(Result::ok) {
            let count = u64::try_from(out.len()).unwrap_or(u64::MAX);
            limits.elements(count.saturating_add(1), item.at)?;
            out.extend(parse(item.kind, item.body, item.at.saturating_add(8)));
        }
    }
    Ok(out)
}

/// The body of the first `kind` atom in the movie's user data (`moov`'s `udta`), such as the
/// `chpl` chapter list Nero's writer puts there, within `limits`: none where there's none.
pub fn user_data<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    kind: &[u8; 4],
) -> Result<Option<Vec<u8>>, Error> {
    let (_, moov) = top_level(source, limits)?;
    let Some(moov) = moov else {
        return Ok(None);
    };
    let body = read_body(source, &moov, limits)?;
    let found = children(&body, moov.data_at)
        .map_while(Result::ok)
        .filter(|c| &c.kind == b"udta")
        .find_map(|udta| child(udta.body, udta.at.saturating_add(8), kind))
        .map(|(atom, _)| atom.to_vec());
    Ok(found)
}

/// One item from its atom's body.
fn parse(kind: [u8; 4], body: &[u8], at: u64) -> Option<Item> {
    let (mut mean, mut name, mut data) = (None, None, None);
    for c in children(body, at).map_while(Result::ok) {
        // `mean` and `name` start with four bytes of version and flags.
        match &c.kind {
            b"mean" => mean = c.body.get(4..),
            b"name" => name = c.body.get(4..),
            b"data" if data.is_none() => data = Some(c.body),
            _ => {}
        }
    }
    let data = data?;
    let data_type = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) & 0x00FF_FFFF;
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let named = match (&kind, mean, name) {
        (b"----", Some(mean), Some(name)) => Some((text(mean), text(name))),
        (b"----", _, _) => return None,
        _ => None,
    };
    Some(Item {
        kind,
        named,
        data_type,
        data: data.get(8..)?.to_vec(),
    })
}

/// The first atom of `kind` among the atoms of `data`, its body and where that starts.
fn child<'a>(data: &'a [u8], at: u64, kind: &[u8; 4]) -> Option<(&'a [u8], u64)> {
    children(data, at)
        .map_while(Result::ok)
        .find(|c| &c.kind == kind)
        .map(|c| (c.body, c.at.saturating_add(8)))
}
