//! A music file's pictures, such as its front cover, which ffprobe lists as video streams
//! marked `attached_pic`: a FLAC file's picture blocks (RFC 9639, 8.8), an MP3 file's ID3v2
//! picture frames, an MP4 file's `covr` items, and the covers in a Monkey's Audio file's APE
//! tag. Their media type, description and size are read, and the first bytes of each, not the
//! pictures.

use pieria_core::{Error, Limits, Source, read_exact_at};

use super::{ape, id3, read_up_to};

/// How many of a picture's bytes are kept.
pub(crate) const HEAD: usize = 4096;

/// One picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Its media type, such as `image/jpeg`.
    pub media_type: String,
    /// What it shows, as the file describes it; often empty.
    pub description: String,
    /// The picture's size in bytes.
    pub size: u64,
    /// Its first bytes, up to 4 KiB of them, by which its format can be told.
    pub head: Vec<u8>,
}

/// FLAC's picture block type.
const FLAC_PICTURE: u8 = 6;

/// The pictures of the music file in `source`, in the file's order, within `limits`, as
/// attachments numbered on from `first`, the file's stream count.
pub(crate) fn attachments<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    first: usize,
) -> Result<Vec<crate::Attachment>, Error> {
    Ok(pictures(source, limits)?
        .into_iter()
        .enumerate()
        .map(|(i, p)| crate::Attachment {
            name: p.description,
            media_type: p.media_type,
            size: p.size,
            index: first.saturating_add(i),
            attached_pic: true,
        })
        .collect())
}

/// The pictures of the FLAC, MP3, MP4 or Monkey's Audio file in `source`, in the file's order,
/// within `limits`: as many as the report's attachments, which are these. Other files give none.
pub fn pictures<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Vec<Picture>, Error> {
    let mut head = [0u8; 12];
    let got = read_up_to(source, 0, &mut head)?;
    let head = head.get(..got).unwrap_or_default();
    if head.starts_with(b"fLaC") {
        return flac(source, 0, limits);
    }
    if crate::RawFile::sniff(source)? == Some(crate::RawFile::Ape) {
        let pictures = ape::Tag::read(source, limits)?.map(|t| t.pictures());
        if let Some(pictures) = pictures.filter(|p| !p.is_empty()) {
            return Ok(pictures);
        }
    }
    if let Some(size) = id3::tag_size(head) {
        let mut marker = [0u8; 4];
        if read_up_to(source, size, &mut marker)? == 4 && &marker == b"fLaC" {
            return flac(source, size, limits);
        }
        let Ok(len) = limits.allocation(size, 0) else {
            return Ok(Vec::new());
        };
        let mut tag = vec![0u8; len];
        read_exact_at(source, 0, &mut tag)?;
        return Ok(id3::pictures(&tag));
    }
    if head
        .get(4..8)
        .is_some_and(|kind| kind == b"ftyp" || kind == b"moov")
    {
        return Ok(pieria_mp4::items(source, limits)?
            .iter()
            .filter(|item| &item.kind == b"covr")
            .filter_map(|item| {
                // The `data` atom's types for pictures: 13 JPEG, 14 PNG, 27 BMP.
                let media_type = match item.data_type {
                    13 => "image/jpeg",
                    14 => "image/png",
                    27 => "image/bmp",
                    _ => return None,
                };
                Some(Picture {
                    media_type: media_type.to_owned(),
                    description: String::new(),
                    size: u64::try_from(item.data.len()).ok()?,
                    head: item.data.get(..HEAD).unwrap_or(&item.data).to_vec(),
                })
            })
            .collect());
    }
    Ok(Vec::new())
}

/// A FLAC file's picture blocks, its marker at byte `at`.
fn flac<S: Source + ?Sized>(source: &S, at: u64, limits: &Limits) -> Result<Vec<Picture>, Error> {
    let mut out = Vec::new();
    let mut at = at.saturating_add(4);
    for step in 1.. {
        limits.elements(step, at)?;
        let mut header = [0u8; 4];
        if read_up_to(source, at, &mut header)? < 4 {
            break;
        }
        let [kind, a, b, c] = header;
        let len = u64::from(u32::from_be_bytes([0, a, b, c]));
        let body = at.saturating_add(4);
        if kind & 0x7F == FLAC_PICTURE
            && let Some(picture) = flac_picture(source, body, len, limits)?
        {
            out.push(picture);
        }
        if kind & 0x80 != 0 {
            break;
        }
        at = body.saturating_add(len);
    }
    Ok(out)
}

/// The picture block of `len` bytes at `at`: its type, its media type and description each
/// after their length, four numbers of its size and colours, then the picture after its length.
/// None for a block whose parts don't fit in it.
fn flac_picture<S: Source + ?Sized>(
    source: &S,
    at: u64,
    len: u64,
    limits: &Limits,
) -> Result<Option<Picture>, Error> {
    let end = at.saturating_add(len);
    let mut next = at.saturating_add(4);
    let string = |next: &mut u64| -> Result<Option<String>, Error> {
        let mut length = [0u8; 4];
        if next.saturating_add(4) > end || read_up_to(source, *next, &mut length)? < 4 {
            return Ok(None);
        }
        let length = u64::from(u32::from_be_bytes(length));
        let start = next.saturating_add(4);
        if start.saturating_add(length) > end {
            return Ok(None);
        }
        let Ok(size) = limits.allocation(length, start) else {
            return Ok(None);
        };
        let mut bytes = vec![0u8; size];
        read_exact_at(source, start, &mut bytes)?;
        *next = start.saturating_add(length);
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    };
    let Some(media_type) = string(&mut next)? else {
        return Ok(None);
    };
    let Some(description) = string(&mut next)? else {
        return Ok(None);
    };
    // Width, height, colour depth and the number of colours, then the picture's length.
    next = next.saturating_add(16);
    let mut size = [0u8; 4];
    if next.saturating_add(4) > end || read_up_to(source, next, &mut size)? < 4 {
        return Ok(None);
    }
    let size = u64::from(u32::from_be_bytes(size));
    let start = next.saturating_add(4);
    if start.saturating_add(size) > end {
        return Ok(None);
    }
    let mut head = vec![0; usize::try_from(size).unwrap_or(HEAD).min(HEAD)];
    let held = read_up_to(source, start, &mut head)?;
    head.truncate(held);
    Ok(Some(Picture {
        media_type,
        description,
        size,
        head,
    }))
}
