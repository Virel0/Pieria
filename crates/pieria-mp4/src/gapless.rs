//! Apple's note of an encoder's delay and padding: the `iTunSMPB` item that Apple's encoder
//! writes in the movie's user data instead of an edit list, as observed in its files
//! (`docs/observations/m4a-gapless.md`): `udta`, then `meta` (four zero bytes before its
//! atoms), then `ilst`, then a `----` item whose `mean` is `com.apple.iTunes` and whose `name`
//! is `iTunSMPB`, and whose `data` holds text: space-separated hexadecimal fields, the second
//! the samples of priming at the start and the third the samples of padding at the end, in
//! the track's time scale.

use crate::atom::children;

/// The samples an encoder put before and after the audio, as Apple's `iTunSMPB` note gives
/// them, in the track's time scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gapless {
    /// Samples of priming at the start.
    pub priming: u32,
    /// Samples of padding at the end.
    pub padding: u32,
    /// The ID of the track the movie atom lists last before the note's user data: the one
    /// ffmpeg applies the note to (`docs/observations/m4a-gapless.md`). None when the user
    /// data comes before every track.
    pub track: Option<u32>,
}

/// The note in a user data atom's body, if it holds one that reads as observed. Anything
/// else, malformed or not, is no note.
pub(crate) fn read(udta: &[u8], at: u64) -> Option<Gapless> {
    let meta = child(udta, at, b"meta")?;
    // ISO's full-atom header before the atoms, which Apple's files have; QuickTime's form
    // goes straight to them.
    let (items, items_at) = match meta.0 {
        [0, 0, 0, 0, rest @ ..] => (rest, meta.1.saturating_add(4)),
        _ => meta,
    };
    let ilst = child(items, items_at, b"ilst")?;
    children(ilst.0, ilst.1)
        .filter_map(Result::ok)
        .filter(|c| &c.kind == b"----")
        .find_map(|item| note(item.body, item.at.saturating_add(8)))
}

/// The first atom of `kind` among the atoms of `data`, its body and where that starts.
fn child<'a>(data: &'a [u8], at: u64, kind: &[u8; 4]) -> Option<(&'a [u8], u64)> {
    children(data, at)
        .map_while(Result::ok)
        .find(|c| &c.kind == kind)
        .map(|c| (c.body, c.at.saturating_add(8)))
}

/// A `----` item's note, if it's `com.apple.iTunes`'s `iTunSMPB`.
fn note(item: &[u8], at: u64) -> Option<Gapless> {
    let mut mean = None;
    let mut name = None;
    let mut data = None;
    for c in children(item, at).map_while(Result::ok) {
        // Each starts with four bytes of version and flags; `data` with four more, its type
        // and locale.
        match &c.kind {
            b"mean" => mean = c.body.get(4..),
            b"name" => name = c.body.get(4..),
            b"data" => data = c.body.get(8..),
            _ => {}
        }
    }
    if mean? != b"com.apple.iTunes" || name? != b"iTunSMPB" {
        return None;
    }
    let text = std::str::from_utf8(data?).ok()?;
    let mut fields = text.split_ascii_whitespace();
    let mut hex = || u32::from_str_radix(fields.next()?, 16).ok();
    let _reserved = hex()?;
    Some(Gapless {
        priming: hex()?,
        padding: hex()?,
        track: None,
    })
}

#[cfg(test)]
mod tests;
