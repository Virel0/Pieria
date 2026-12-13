//! MP4 metadata items (`pieria_mp4::items`) as ffmpeg names them
//! (`docs/observations/tag-copying.md`): the items below by their names, a track or disc as its
//! number and total (`3/12`, or `3` without a total), the compilation flag as `1` or `0`, a
//! named (`----`) text item by its name. Other items, and the encoder's name (`©too`), aren't
//! read.

use pieria_mp4::Item;

/// Text items and the names ffmpeg gives them.
const TEXT: [(&[u8; 4], &str); 11] = [
    (b"\xA9nam", "title"),
    (b"\xA9ART", "artist"),
    (b"aART", "album_artist"),
    (b"\xA9alb", "album"),
    (b"\xA9wrt", "composer"),
    (b"\xA9day", "date"),
    (b"\xA9gen", "genre"),
    (b"\xA9cmt", "comment"),
    (b"\xA9grp", "grouping"),
    (b"\xA9lyr", "lyrics"),
    (b"cprt", "copyright"),
];

/// Data types of `data` atoms: text in UTF-8, and integers.
const UTF8: u32 = 1;

/// The tags `items` give.
pub(super) fn tags(items: &[Item]) -> Vec<(String, String)> {
    let mut tags = super::Gathered::default();
    for item in items {
        let text = || String::from_utf8_lossy(&item.data).into_owned();
        let value = match (&item.kind, &item.named) {
            (b"----", Some((_, name))) if item.data_type == UTF8 => Some((name.clone(), text())),
            (b"trkn", _) => position(&item.data).map(|v| ("track".to_owned(), v)),
            (b"disk", _) => position(&item.data).map(|v| ("disc".to_owned(), v)),
            (b"cpil", _) => flag(&item.data).map(|v| ("compilation".to_owned(), v)),
            (kind, None) if item.data_type == UTF8 => TEXT
                .iter()
                .find(|(k, _)| *k == kind)
                .map(|(_, name)| ((*name).to_owned(), text())),
            _ => None,
        };
        if let Some((name, value)) = value {
            tags.add(&name, &value);
        }
    }
    tags.into_vec()
}

/// A track or disc item's number and total: two bytes reserved, the number, the total.
fn position(data: &[u8]) -> Option<String> {
    let &[_, _, n0, n1, t0, t1, ..] = data else {
        return None;
    };
    let (number, total) = (u16::from_be_bytes([n0, n1]), u16::from_be_bytes([t0, t1]));
    Some(match total {
        0 => number.to_string(),
        _ => format!("{number}/{total}"),
    })
}

/// A flag: its one byte as a number.
fn flag(data: &[u8]) -> Option<String> {
    data.last().map(|&b| b.to_string())
}
