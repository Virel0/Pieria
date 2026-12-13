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
//!
//! Other files give none. An encoder's own name isn't a tag (the writer puts its own), nor are
//! pictures, which ffmpeg reads as streams, nor a channel mask, which it reads as the layout.

use pieria_core::{Error, Limits, Source, read_exact_at};

mod id3;
mod ilst;
#[cfg(test)]
mod tests;
mod vorbis;

/// The tags of the music file in `source`, as (name, value) pairs in the file's order, within
/// `limits`. A name that comes more than once in a Vorbis comment comes once, its values joined
/// with `;`, as ffmpeg joins them. A tag a file holds damaged ends the reading quietly with what
/// came before; only reading the file can fail.
pub fn read<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
) -> Result<Vec<(String, String)>, Error> {
    let mut head = [0u8; 12];
    let got = read_up_to(source, 0, &mut head)?;
    let head = head.get(..got).unwrap_or_default();
    let id3 = id3::tag_size(head);
    if head.starts_with(b"fLaC") {
        return flac(source, 0, limits);
    }
    if let Some(size) = id3 {
        let mut marker = [0u8; 4];
        if read_up_to(source, size, &mut marker)? == 4 && &marker == b"fLaC" {
            return flac(source, size, limits);
        }
        let len = limits.allocation(size, 0)?;
        let mut tag = vec![0u8; len];
        read_exact_at(source, 0, &mut tag)?;
        return Ok(id3::frames(&tag));
    }
    if head.starts_with(b"OggS") {
        return ogg(source, limits);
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

/// A FLAC file's Vorbis comments, its marker at byte `at`.
fn flac<S: Source + ?Sized>(
    source: &S,
    at: u64,
    limits: &Limits,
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
            let mut body = vec![0u8; limits.allocation(len, at)?];
            read_exact_at(source, at.saturating_add(4), &mut body)?;
            return Ok(vorbis::comments(&body));
        }
        if kind & 0x80 != 0 {
            break;
        }
        at = at.saturating_add(4).saturating_add(len);
    }
    Ok(Vec::new())
}

/// The comments of an Ogg file's first stream: the packet after its first.
fn ogg<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Vec<(String, String)>, Error> {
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
                if let Some(comments) = vorbis::header_comments(packet.data, flac) {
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

/// Adds `value` under `name` to `tags`, or where `name` is there already (letter case aside),
/// to its value after a `;`. A tag without a name is left out.
pub(crate) fn add(tags: &mut Vec<(String, String)>, name: &str, value: &str) {
    if name.is_empty() {
        return;
    }
    match tags.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        Some((_, v)) => {
            v.push(';');
            v.push_str(value);
        }
        None => tags.push((name.to_owned(), value.to_owned())),
    }
}
