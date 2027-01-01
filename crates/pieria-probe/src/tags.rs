//! A music file's tags, named as ffmpeg's demuxers name the metadata they read, which is what
//! ffmpeg's `-map_metadata 0` hands a muxer (`docs/observations/tag-copying.md`): `title`,
//! `artist`, `album`, `album_artist`, `track`, `disc`, `date`, `genre`, `composer`, `comment`
//! and the others below, and any other name as the file writes it, such as
//! `REPLAYGAIN_TRACK_GAIN`. [`read`] finds them by the file's kind:
//!
//! - **FLAC files:** the Vorbis comment block (RFC 9639, 8.6).
//! - **Ogg files:** the first stream's comment header, Vorbis's (Vorbis I specification, 5),
//!   Opus's (RFC 7845, 5.2) or FLAC's.
//! - **MP3 files:** the ID3v2 tag at the start (id3.org's ID3v2.2, 2.3 and 2.4 documents).
//! - **MP4 and M4A files:** the movie's metadata items (`pieria_mp4::items`).
//! - **ASF files:** the header's titles and named tags (`pieria_asf`).
//! - **AVI files:** the `INFO` list's texts (`pieria_avi`).
//! - **Monkey's Audio and Musepack files:** the APE tag at the end, or without one
//!   the ID3v2 tag at the start.
//! - **WavPack files:** the APE tag at the end, and the ID3v1 tag after it for what it leaves out.
//! - **WAV and AIFF files:** their text chunks and the ID3v2 tag in a chunk of its own.
//!
//! Other files give none. An encoder's own name isn't a tag (the writer puts its own), nor are
//! pictures, which ffmpeg reads as streams, nor a channel mask, which it reads as the layout.

use std::collections::{BTreeMap, HashMap, HashSet};

use pieria_core::{Error, Limits, Source, read_exact_at};

pub use chapter_tags::chapters;
pub use pictures::{Picture, pictures};

mod ape;
mod asf;
mod avi;
mod chapter_tags;
mod id3;
mod id3v1;
mod ilst;
pub(crate) mod matroska;
mod pcm;
pub(crate) mod pictures;
#[cfg(test)]
mod tests;
mod text;
mod vorbis;

/// The tags of the music file in `source`, as (name, value) pairs in the file's order, within
/// `limits`. A name that comes more than once in a Vorbis comment comes once, its values joined
/// with `;`, as ffmpeg joins them. A tag a file holds damaged ends the reading quietly with what
/// came before, and one larger than `limits` allow is left unread; only reading the file can
/// fail.
pub fn read<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
) -> Result<Vec<(String, String)>, Error> {
    let mut head = [0u8; 12];
    let got = read_up_to(source, 0, &mut head)?;
    let head = head.get(..got).unwrap_or_default();
    let id3 = id3::tag_size(head);
    match crate::RawFile::of(head) {
        Some(crate::RawFile::Pcm) => {
            return pcm::tags(source, head.starts_with(b"FORM"), limits);
        }
        Some(crate::RawFile::WavPack) => {
            let mut tags = id3v1::tags(source)?;
            let ape = ape::Tag::read(source, limits)?;
            tags.extend(ape.map(|t| t.texts()).unwrap_or_default());
            return Ok(last_told(tags));
        }
        _ => {}
    }
    if ape::ends(source)? {
        let tags = ape::Tag::read(source, limits)?.map(|t| t.texts());
        if let Some(tags) = tags.filter(|tags| !tags.is_empty()) {
            return Ok(tags);
        }
    }
    if head.starts_with(b"fLaC") {
        return flac(source, 0, limits, vorbis::comments);
    }
    if let Some(size) = id3 {
        let mut marker = [0u8; 4];
        if read_up_to(source, size, &mut marker)? == 4 && &marker == b"fLaC" {
            return flac(source, size, limits, vorbis::comments);
        }
        // A tag larger than the limits allow is left unread, as damage is.
        let Ok(len) = limits.allocation(size, 0) else {
            return Ok(Vec::new());
        };
        let mut tag = vec![0u8; len];
        read_exact_at(source, 0, &mut tag)?;
        return Ok(id3::frames(&tag));
    }
    if head.starts_with(b"OggS") {
        return ogg(source, limits, vorbis::comments);
    }
    if head.starts_with(&[0x30, 0x26, 0xB2, 0x75]) {
        return asf::tags(source, limits);
    }
    if head.starts_with(b"RIFF") && head.ends_with(b"AVI ") {
        return avi::tags(source, limits);
    }
    if head
        .get(4..8)
        .is_some_and(|kind| kind == b"ftyp" || kind == b"moov")
    {
        let items = pieria_mp4::items(source, limits)?;
        return Ok(ilst::tags(&items));
    }
    Ok(Vec::new())
}

/// The Vorbis comment fields of a FLAC file (an ID3v2 tag before it aside) or an Ogg file's
/// first stream, each as the file holds it, none renamed or joined, within `limits`; none for
/// other files.
pub(crate) fn comment_fields<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
) -> Result<Vec<(String, String)>, Error> {
    let mut head = [0u8; 10];
    let got = read_up_to(source, 0, &mut head)?;
    let head = head.get(..got).unwrap_or_default();
    let at = id3::tag_size(head).unwrap_or(0);
    let mut marker = [0u8; 4];
    if read_up_to(source, at, &mut marker)? == 4 && &marker == b"fLaC" {
        return flac(source, at, limits, vorbis::fields);
    }
    if head.starts_with(b"OggS") {
        return ogg(source, limits, vorbis::fields);
    }
    Ok(Vec::new())
}

/// A FLAC file's Vorbis comments, its marker at byte `at`, read by `parse`.
fn flac<S: Source + ?Sized>(
    source: &S,
    at: u64,
    limits: &Limits,
    parse: vorbis::Parse,
) -> Result<Vec<(String, String)>, Error> {
    let mut at = at.saturating_add(4);
    for step in 1.. {
        limits.elements(step, at)?;
        let mut header = [0u8; 4];
        if read_up_to(source, at, &mut header)? < 4 {
            break;
        }
        let [kind, a, b, c] = header;
        let len = u64::from(u32::from_be_bytes([0, a, b, c]));
        if kind & 0x7F == vorbis::FLAC_BLOCK {
            let Ok(len) = limits.allocation(len, at) else {
                return Ok(Vec::new());
            };
            let mut body = vec![0u8; len];
            read_exact_at(source, at.saturating_add(4), &mut body)?;
            return Ok(parse(&body));
        }
        if kind & 0x80 != 0 {
            break;
        }
        at = at.saturating_add(4).saturating_add(len);
    }
    Ok(Vec::new())
}

/// The comments of an Ogg file's first stream, the packet after its first, read by `parse`.
fn ogg<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    parse: vorbis::Parse,
) -> Result<Vec<(String, String)>, Error> {
    let mut reader = pieria_ogg::OggReader::new(source, *limits);
    let mut serial = None;
    let mut flac = false;
    // A stream's headers come first; a few packets in, there are none left to find.
    for _ in 0..16 {
        let Some(packet) = reader.next_packet()? else {
            break;
        };
        match serial {
            None if packet.first => {
                serial = Some(packet.serial);
                flac = pieria_ogg::identify(packet.data) == pieria_ogg::OggCodec::Flac;
            }
            Some(s) if s == packet.serial => {
                if let Some(comments) = vorbis::header_comments(packet.data, flac, parse) {
                    return Ok(comments);
                }
                // FLAC in Ogg carries its metadata blocks a packet each, in any order.
                if !flac {
                    break;
                }
            }
            _ => {}
        }
    }
    Ok(Vec::new())
}

/// `tags` as a report gives them ([`crate::Report::tags`]): each name in lower case, a later
/// one taking the place of an earlier one.
pub(crate) fn in_lower_case(tags: Vec<(String, String)>) -> BTreeMap<String, String> {
    tags.into_iter()
        .map(|(name, value)| (name.to_lowercase(), value))
        .collect()
}

/// The comments of an Ogg stream's packet, if it is the stream's comment header (Vorbis's,
/// Opus's, or for a FLAC stream, `flac`, a Vorbis comment block), named as [`read`] names them.
pub(crate) fn stream_comments(packet: &[u8], flac: bool) -> Option<Vec<(String, String)>> {
    vorbis::header_comments(packet, flac, vorbis::comments)
}

/// `tags` with the last of each name alone, letter case aside, in the order they came.
fn last_of_each(mut tags: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    tags.reverse();
    tags.retain(|(name, _)| seen.insert(name.to_lowercase()));
    tags.reverse();
    tags
}

/// `tags` with the last of each name alone, letter case aside, as [`last_of_each`], but that an
/// empty value doesn't take the place of one that isn't.
fn last_told(mut tags: Vec<(String, String)>) -> Vec<(String, String)> {
    let told: HashSet<String> = tags
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, _)| name.to_lowercase())
        .collect();
    tags.retain(|(name, value)| !value.is_empty() || !told.contains(&name.to_lowercase()));
    last_of_each(tags)
}

/// Reads up to `buf.len()` bytes at `at`, as many as the source holds there.
fn read_up_to<S: Source + ?Sized>(source: &S, at: u64, buf: &mut [u8]) -> Result<usize, Error> {
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..).filter(|r| !r.is_empty()) {
        match source.read_at(at.saturating_add(got as u64), rest) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Error::Read {
                    at: at.saturating_add(got as u64),
                    kind: e.kind(),
                });
            }
        }
    }
    Ok(got)
}

/// Tags being gathered: in the order their names first came, a name given again (letter case
/// aside) adding its value to the first's after a `;`. Names are found by their lower case, so
/// gathering takes time in proportion to the tags, however many a file holds.
#[derive(Debug, Default)]
pub(crate) struct Gathered {
    tags: Vec<(String, String)>,
    at: HashMap<String, usize>,
}

impl Gathered {
    /// Adds `value` under `name`. A tag without a name is left out.
    pub(crate) fn add(&mut self, name: &str, value: &str) {
        if name.is_empty() {
            return;
        }
        let key = name.to_lowercase();
        match self.at.get(&key).and_then(|&i| self.tags.get_mut(i)) {
            Some((_, v)) => {
                v.push(';');
                v.push_str(value);
            }
            None => {
                self.at.insert(key, self.tags.len());
                self.tags.push((name.to_owned(), value.to_owned()));
            }
        }
    }

    /// The tags gathered.
    pub(crate) fn into_vec(self) -> Vec<(String, String)> {
        self.tags
    }
}
