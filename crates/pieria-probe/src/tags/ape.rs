//! APE tags, which end Monkey's Audio, Musepack and WavPack files: items, each a name and a
//! value, and a footer of 32 bytes that says how long they are, perhaps before an ID3v1 tag. The layout is observed
//! (`docs/observations/ape-tags.md`), as are the names, which ffmpeg takes as the file has them.

use pieria_core::{Error, Limits, Source, read_exact_at};

use super::id3v1::LENGTH as ID3V1;
use super::pictures::{HEAD, Picture};
use super::{last_of_each, read_up_to};

const FOOTER: usize = 32;

/// An APE tag's items, as the file has them.
pub(super) struct Tag {
    items: Vec<u8>,
    count: u32,
}

/// One item.
struct Item<'a> {
    name: &'a str,
    value: &'a [u8],
    /// Whether the value is data, such as a picture, and not text or a link.
    binary: bool,
}

/// Whether `source` is a file that keeps its tags in an APE tag at its end.
pub(super) fn ends<S: Source + ?Sized>(source: &S) -> Result<bool, Error> {
    let file = crate::RawFile::sniff(source)?;
    Ok(matches!(
        file,
        Some(crate::RawFile::Ape | crate::RawFile::Musepack)
    ))
}

impl Tag {
    /// The tag at the end of `source`; `None` for a file without one, and for one larger than
    /// `limits` allow.
    pub(super) fn read<S: Source + ?Sized>(
        source: &S,
        limits: &Limits,
    ) -> Result<Option<Self>, Error> {
        let size = source.size().unwrap_or(0);
        for end in [Some(size), size.checked_sub(ID3V1 as u64)] {
            let Some(at) = end.and_then(|end| end.checked_sub(FOOTER as u64)) else {
                break;
            };
            let mut footer = [0u8; FOOTER];
            if read_up_to(source, at, &mut footer)? < FOOTER || !footer.starts_with(b"APETAGEX") {
                continue;
            }
            // After the name and the version: the items' and the footer's length, and a count.
            let long = |from: usize| {
                let bytes = footer.get(from..).and_then(|b| b.first_chunk());
                bytes.map_or(0, |b| u32::from_le_bytes(*b))
            };
            let len = u64::from(long(12)).saturating_sub(FOOTER as u64);
            let (Some(from), Ok(len)) = (at.checked_sub(len), limits.allocation(len, at)) else {
                return Ok(None);
            };
            let mut items = vec![0u8; len];
            read_exact_at(source, from, &mut items)?;
            return Ok(Some(Self {
                items,
                count: long(16),
            }));
        }
        Ok(None)
    }

    /// The items, up to the first that doesn't fit in the tag or has a name that isn't text.
    fn items(&self) -> impl Iterator<Item = Item<'_>> {
        let mut rest = self.items.as_slice();
        (0..self.count).map_while(move |_| {
            let (len, after) = rest.split_first_chunk()?;
            let (flags, after) = after.split_first_chunk()?;
            let end = after.iter().position(|&b| b == 0)?;
            let (name, after) = (after.get(..end)?, after.get(end + 1..)?);
            let len = usize::try_from(u32::from_le_bytes(*len)).ok()?;
            let (value, after) = after.split_at_checked(len)?;
            rest = after;
            Some(Item {
                name: std::str::from_utf8(name).ok()?,
                value,
                binary: u32::from_le_bytes(*flags) >> 1 & 3 == 1,
            })
        })
    }

    /// The texts and links, a value of several parts with `;` between them, but for the
    /// encoder's name and items without one.
    pub(super) fn texts(&self) -> Vec<(String, String)> {
        let texts = self
            .items()
            .filter(|i| !i.binary && !i.name.is_empty())
            .filter(|i| !i.name.eq_ignore_ascii_case("encoder"))
            .map(|i| {
                let value = String::from_utf8_lossy(i.value).replace('\0', ";");
                (i.name.to_owned(), value)
            });
        last_of_each(texts.collect())
    }

    /// The pictures: `Cover Art (Front)` and the like, each a file name and then the picture.
    pub(super) fn pictures(&self) -> Vec<Picture> {
        let covers = self.items().filter(|i| {
            let start = i.name.get(..9);
            i.binary && start.is_some_and(|s| s.eq_ignore_ascii_case("cover art"))
        });
        covers
            .filter_map(|i| {
                let end = i.value.iter().position(|&b| b == 0)?;
                let (name, data) = (i.value.get(..end)?, i.value.get(end + 1..)?);
                Some(Picture {
                    media_type: media_type(data)?.to_owned(),
                    description: String::from_utf8_lossy(name).into_owned(),
                    size: data.len() as u64,
                    head: data.get(..HEAD).unwrap_or(data).to_vec(),
                })
            })
            .collect()
    }
}

/// The kind of picture `data` is, by its first bytes, as the tag doesn't say.
fn media_type(data: &[u8]) -> Option<&'static str> {
    match data {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'B', b'M', ..] => Some("image/bmp"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
