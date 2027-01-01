//! What WAV and AIFF files say beside their sound, in chunks before or after it, named as ffmpeg
//! names it (`docs/observations/wav-aiff-wavpack-tags.md`):
//!
//! - **WAV, RF64 and BW64:** the texts of `INFO` lists (Microsoft and IBM's Multimedia
//!   Programming Interface and Data Specifications 1.0) and the broadcast extension, `bext`
//!   (EBU Tech 3285).
//! - **AIFF and AIFF-C:** the name, author, copyright and annotation chunks (Apple's AIFF 1.3).
//! - **Both:** an ID3v2 tag in a chunk named `id3 ` or `ID3 `.
//!
//! Where several give a name, the ID3v2 tag's value counts before an `INFO` list's or a text
//! chunk's, and those before the broadcast extension's; of the same kind, the last. An empty
//! value never counts before one that isn't (`docs/decisions/tag-copying.md`).

use pieria_core::{Error, Limits, Source};
use pieria_pcm::Chunk;

use super::text::text;
use super::{id3, last_told, read_up_to};

type Tags = Vec<(String, String)>;

/// The tags of the WAV file in `source`, or of the AIFF file where `aiff`, within `limits`: a
/// chunk larger than they allow is left unread, and together the chunks read take no more than
/// one may.
pub(super) fn tags<S: Source + ?Sized>(
    source: &S,
    aiff: bool,
    limits: &Limits,
) -> Result<Tags, Error> {
    let mut reader = Reader {
        source,
        end: source.size().unwrap_or(u64::MAX),
        limits: *limits,
    };
    let (mut broadcast, mut texts, mut id3) = (Tags::new(), Tags::new(), Tags::new());
    for chunk in pieria_pcm::chunks(source, limits)? {
        match (&chunk.id, aiff) {
            (b"id3 " | b"ID3 ", _) => id3.extend(reader.id3(chunk)?),
            (b"LIST", false) => {
                let mut kind = [0u8; 4];
                // Other lists hold cue labels, or even sound.
                if read_up_to(source, chunk.at, &mut kind)? == 4 && &kind == b"INFO" {
                    let list = reader.read(chunk.at, u64::from(chunk.size))?;
                    let said = list.as_ref().and_then(|list| list.get(4..));
                    texts.extend(info(said.unwrap_or_default()));
                }
            }
            (b"bext", false) => {
                let said = reader.read(chunk.at, u64::from(chunk.size))?;
                broadcast.extend(said.map(|said| bext(&said)).unwrap_or_default());
            }
            (id, true) => {
                let name = match id {
                    b"NAME" => "title",
                    b"AUTH" => "author",
                    b"(c) " => "copyright",
                    b"ANNO" => "comment",
                    _ => continue,
                };
                let said = reader.read(chunk.at, u64::from(chunk.size))?;
                texts.extend(said.map(|said| (name.to_owned(), text(&said))));
            }
            _ => {}
        }
    }
    broadcast.append(&mut texts);
    broadcast.append(&mut id3);
    Ok(last_told(broadcast))
}

/// Reads chunks, and keeps count of how much they take.
struct Reader<'a, S: ?Sized> {
    source: &'a S,
    /// Where the source ends.
    end: u64,
    /// The limits, the allocation's less what was read.
    limits: Limits,
}

impl<S: Source + ?Sized> Reader<'_, S> {
    /// The `size` bytes at `at`, as many as the source holds; `None` where the limits don't
    /// allow them.
    fn read(&mut self, at: u64, size: u64) -> Result<Option<Vec<u8>>, Error> {
        let size = size.min(self.end.saturating_sub(at));
        let Ok(len) = self.limits.allocation(size, at) else {
            return Ok(None);
        };
        self.limits.max_allocation = self.limits.max_allocation.saturating_sub(size);
        let mut bytes = vec![0u8; len];
        let got = read_up_to(self.source, at, &mut bytes)?;
        bytes.truncate(got);
        Ok(Some(bytes))
    }

    /// The tags of the ID3v2 tag in `chunk`, its length its own where the chunk's is wrong.
    fn id3(&mut self, chunk: Chunk) -> Result<Tags, Error> {
        let mut head = [0u8; 10];
        let got = read_up_to(self.source, chunk.at, &mut head)?;
        let Some(size) = id3::tag_size(head.get(..got).unwrap_or_default()) else {
            return Ok(Tags::new());
        };
        let tag = self.read(chunk.at, size)?;
        Ok(tag.map(|tag| id3::frames(&tag)).unwrap_or_default())
    }
}

/// The texts of an `INFO` list, `bytes` after its type, up to the first cut short. The
/// encoder's (`ISFT`) isn't a tag.
fn info(bytes: &[u8]) -> Tags {
    let mut tags = Tags::new();
    let mut rest = bytes;
    while let Some((&[a, b, c, d, s0, s1, s2, s3], after)) = rest.split_first_chunk::<8>() {
        let size = u32::from_le_bytes([s0, s1, s2, s3]);
        let Some((said, after)) = usize::try_from(size)
            .ok()
            .and_then(|size| after.split_at_checked(size))
        else {
            break;
        };
        rest = match after {
            // Some writers leave the pad byte after an odd length out, so that the next
            // text's code, which starts with a letter or digit, comes at once.
            [pad, padded @ ..] if size % 2 == 1 && !pad.is_ascii_alphanumeric() => padded,
            _ => after,
        };
        if let Some(name) = info_name([a, b, c, d]) {
            tags.push((name, text(said)));
        }
    }
    tags
}

/// The name ffmpeg gives the `INFO` text of `code`, letter case aside, or the code itself;
/// `None` for the encoder's, and for a code that isn't ASCII.
fn info_name(code: [u8; 4]) -> Option<String> {
    let name = match &code.map(|b| b.to_ascii_uppercase()) {
        b"IART" => "artist",
        b"ICMT" => "comment",
        b"ICOP" => "copyright",
        b"ICRD" => "date",
        b"IGNR" => "genre",
        b"ILNG" => "language",
        b"INAM" => "title",
        b"IPRD" => "album",
        b"IPRT" | b"ITRK" => "track",
        b"ISFT" => return None,
        b"ISMP" => "timecode",
        b"ITCH" => "encoded_by",
        _ if code.iter().all(|b| (b' '..=b'~').contains(b)) => {
            return Some(code.iter().map(|&b| char::from(b)).collect());
        }
        _ => return None,
    };
    Some(name.to_owned())
}

/// What a broadcast extension says (EBU Tech 3285, 2.3): a description, who made it and their
/// reference, the date and time, the samples since midnight, from version 1 on the UMID, and how
/// it was coded. Fields a chunk is too short for, or that are empty, are left out.
fn bext(chunk: &[u8]) -> Tags {
    let field = |from: usize, len: usize| chunk.get(from..from + len).unwrap_or_default();
    let mut tags = vec![
        ("comment", text(field(0, 256))),
        ("encoded_by", text(field(256, 32))),
        ("originator_reference", text(field(288, 32))),
        ("date", text(field(320, 10))),
        ("creation_time", text(field(330, 8))),
    ];
    if let Some(samples) = field(338, 8).first_chunk() {
        tags.push(("time_reference", u64::from_le_bytes(*samples).to_string()));
    }
    let umid = match field(346, 2) {
        [0, 0] => &[],
        _ => field(348, 64),
    };
    // A basic UMID leaves the second half empty.
    let used = match umid.split_at_checked(32) {
        Some((_, rest)) if rest.iter().any(|&b| b != 0) => umid,
        Some((basic, _)) if basic.iter().any(|&b| b != 0) => basic,
        _ => &[],
    };
    if !used.is_empty() {
        let digits: String = used.iter().map(|b| format!("{b:02X}")).collect();
        tags.push(("umid", format!("0x{digits}")));
    }
    tags.push(("coding_history", text(chunk.get(602..).unwrap_or_default())));
    tags.into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

#[cfg(test)]
mod tests;
