//! The track list (RFC 9559, section 5.1.4).

use pieria_core::{Error, Limits};

use crate::ebml::{Child, as_u64, children, flag, string, uint, utf8};
use crate::media::{self, Audio, Video};
use crate::{compressed, ids};

/// One track of a Matroska file.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The number its blocks name it by.
    pub number: u64,
    /// Its unique ID, if the file gives one (the specification asks for it).
    pub uid: Option<u64>,
    /// What it holds.
    pub kind: TrackKind,
    /// The codec, as Matroska names it, e.g. `V_MPEGH/ISO/HEVC` or `A_OPUS`.
    pub codec_id: String,
    /// What the decoder needs before the first frame (e.g. H.264's parameter sets), with any
    /// zlib compression the track's encodings give it undone.
    pub codec_private: Vec<u8>,
    /// Its name, if it has one.
    pub name: Option<String>,
    /// Its language as a BCP 47 tag, or Matroska's older ISO 639-2 code ("eng" when unset).
    pub language: String,
    /// Whether it may be played.
    pub enabled: bool,
    /// Whether it's a default choice.
    pub default: bool,
    /// Whether it must be shown (forced subtitles).
    pub forced: bool,
    /// For the hard of hearing, if the file says.
    pub hearing_impaired: Option<bool>,
    /// For the visually impaired (audio description), if the file says.
    pub visual_impaired: Option<bool>,
    /// Text describing the video, if the file says.
    pub text_descriptions: Option<bool>,
    /// In the content's original language, if the file says.
    pub original: Option<bool>,
    /// Commentary, if the file says.
    pub commentary: Option<bool>,
    /// How long each frame lasts, in nanoseconds, if the file says.
    pub default_duration_ns: Option<u64>,
    /// Nanoseconds the decoder must decode before its output counts (Opus's pre-skip).
    pub codec_delay_ns: u64,
    /// Nanoseconds of audio to decode before a seek point for correct output (Opus).
    pub seek_pre_roll_ns: u64,
    /// The picture, for a video track.
    pub video: Option<Video>,
    /// The samples, for an audio track.
    pub audio: Option<Audio>,
    /// How the frames (or codec private data) are compressed inside the file, if they are: the
    /// frame readers undo header stripping and zlib.
    pub compression: Option<Compression>,
    /// Whether the frames are encrypted.
    pub encrypted: bool,
    /// Whether the track has more than one compression encoding: [`Track::compression`]
    /// describes only the first, so neither its frames nor its codec private data are
    /// restored.
    pub chained_compression: bool,
    /// The highest BlockAddID the track's blocks give their additions ([`crate::BlockMore`]);
    /// 0 if they carry none.
    pub max_block_addition_id: u64,
    /// Extra data blocks may carry, such as Dolby Vision's configuration.
    pub block_additions: Vec<BlockAddition>,
}

/// What a track holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    /// Video.
    Video,
    /// Audio.
    Audio,
    /// A mix of kinds.
    Complex,
    /// An image shown over the video.
    Logo,
    /// Subtitles or captions.
    Subtitle,
    /// Interactive buttons.
    Buttons,
    /// Data that controls the player.
    Control,
    /// Timed metadata.
    Metadata,
    /// A type this reader doesn't know.
    Other(u64),
}

/// How a track's frames are compressed inside the file (RFC 9559, section 5.1.4.1.31.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compression {
    /// 0 zlib, 1 bzip2, 2 LZO, 3 header stripping.
    pub algorithm: u64,
    /// For header stripping, the bytes removed from the start of every frame.
    pub settings: Vec<u8>,
    /// What's compressed: 1 the frames, 2 the codec private data, 4 the next encoding; added up.
    pub scope: u64,
}

/// Extra data a track's blocks may carry (RFC 9559, section 5.1.4.1.17).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockAddition {
    /// The number blocks give the addition, if set.
    pub value: Option<u64>,
    /// Its name, if the file gives one.
    pub name: Option<String>,
    /// What it is, often a four-character code: `dvcC` or `dvvC` for Dolby Vision.
    pub id_type: u64,
    /// The configuration that goes with it.
    pub extra_data: Vec<u8>,
}

/// What the block addition mappings of every track so far hold: how many, and the bytes they
/// take, each counted as its element's data and the room [`BlockAddition`] takes.
#[derive(Default)]
struct Mappings {
    count: u64,
    bytes: u64,
}

impl Mappings {
    /// Counts one more mapping, whose element's data is `len` bytes long, against `limits`, for
    /// the whole file, before it's read: so one track can't hold millions of tiny mappings,
    /// nor many tracks a few million each.
    fn add(&mut self, len: usize, at: u64, limits: &Limits) -> Result<(), Error> {
        self.count = self.count.saturating_add(1);
        limits.elements(self.count, at)?;
        let room = as_u64(std::mem::size_of::<BlockAddition>());
        self.bytes = self.bytes.saturating_add(as_u64(len)).saturating_add(room);
        limits.allocation(self.bytes, at).map(|_| ())
    }
}

pub(crate) fn parse(body: &[u8], at: u64, limits: &Limits) -> Result<Vec<Track>, Error> {
    let mut tracks: Vec<Track> = Vec::new();
    let mut mappings = Mappings::default();
    for child in children(body, at) {
        let child = child?;
        if child.id != ids::TRACK_ENTRY {
            continue;
        }
        limits.elements(as_u64(tracks.len()).saturating_add(1), child.at)?;
        let track = entry(child.body, child.at, limits, &mut mappings)?;
        if tracks.iter().any(|t| t.number == track.number) {
            return Err(Error::Invalid {
                at: child.at,
                what: "two tracks with the same number",
            });
        }
        tracks.push(track);
    }
    Ok(tracks)
}

fn entry(body: &[u8], at: u64, limits: &Limits, mappings: &mut Mappings) -> Result<Track, Error> {
    let mut t = Track {
        number: 0,
        uid: None,
        kind: TrackKind::Other(0),
        codec_id: String::new(),
        codec_private: Vec::new(),
        name: None,
        language: "eng".to_owned(),
        enabled: true,
        default: true,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        text_descriptions: None,
        original: None,
        commentary: None,
        default_duration_ns: None,
        codec_delay_ns: 0,
        seek_pre_roll_ns: 0,
        video: None,
        audio: None,
        compression: None,
        encrypted: false,
        chained_compression: false,
        max_block_addition_id: 0,
        block_additions: Vec::new(),
    };
    let mut bcp47 = None;
    let mut private_at = at;
    for child in children(body, at) {
        let child = child?;
        if child.id == ids::LANGUAGE_BCP47 {
            bcp47 = Some(string(child.body, child.at)?);
        } else {
            if child.id == ids::CODEC_PRIVATE {
                private_at = child.at;
            }
            if child.id == ids::BLOCK_ADDITION_MAPPING {
                mappings.add(child.body.len(), child.at, limits)?;
            }
            set(&mut t, &child)?;
        }
    }
    if let Some(tag) = bcp47 {
        t.language = tag;
    }
    compressed::codec_private(&mut t, private_at, limits)?;
    if t.number == 0 || t.kind == TrackKind::Other(0) || t.codec_id.is_empty() {
        return Err(Error::Invalid {
            at,
            what: "a track without a number, a type or a codec",
        });
    }
    Ok(t)
}

/// Sets the field of `t` that `child` holds; other elements are left alone.
fn set(t: &mut Track, child: &Child<'_>) -> Result<(), Error> {
    let Child { id, body: b, at } = *child;
    match id {
        ids::TRACK_NUMBER => t.number = uint(b, at)?,
        ids::TRACK_UID => t.uid = Some(uint(b, at)?),
        ids::TRACK_TYPE => t.kind = kind(uint(b, at)?),
        ids::CODEC_ID => t.codec_id = string(b, at)?,
        ids::CODEC_PRIVATE => t.codec_private = b.to_vec(),
        ids::NAME => t.name = Some(utf8(b, at)?),
        ids::LANGUAGE => t.language = string(b, at)?,
        ids::FLAG_ENABLED => t.enabled = flag(b, at)?,
        ids::FLAG_DEFAULT => t.default = flag(b, at)?,
        ids::FLAG_FORCED => t.forced = flag(b, at)?,
        ids::FLAG_HEARING_IMPAIRED => t.hearing_impaired = Some(flag(b, at)?),
        ids::FLAG_VISUAL_IMPAIRED => t.visual_impaired = Some(flag(b, at)?),
        ids::FLAG_TEXT_DESCRIPTIONS => t.text_descriptions = Some(flag(b, at)?),
        ids::FLAG_ORIGINAL => t.original = Some(flag(b, at)?),
        ids::FLAG_COMMENTARY => t.commentary = Some(flag(b, at)?),
        ids::DEFAULT_DURATION => t.default_duration_ns = Some(uint(b, at)?),
        ids::CODEC_DELAY => t.codec_delay_ns = uint(b, at)?,
        ids::SEEK_PRE_ROLL => t.seek_pre_roll_ns = uint(b, at)?,
        ids::VIDEO => t.video = Some(media::video(b, at)?),
        ids::AUDIO => t.audio = Some(media::audio(b, at)?),
        ids::CONTENT_ENCODINGS => encodings(t, b, at)?,
        // Not needed to read the file, so a malformed value is dropped rather than failing it.
        ids::MAX_BLOCK_ADDITION_ID => t.max_block_addition_id = uint(b, at).unwrap_or(0),
        ids::BLOCK_ADDITION_MAPPING => t.block_additions.push(addition(b, at)?),
        _ => {}
    }
    Ok(())
}

fn kind(value: u64) -> TrackKind {
    match value {
        1 => TrackKind::Video,
        2 => TrackKind::Audio,
        3 => TrackKind::Complex,
        16 => TrackKind::Logo,
        17 => TrackKind::Subtitle,
        18 => TrackKind::Buttons,
        32 => TrackKind::Control,
        33 => TrackKind::Metadata,
        other => TrackKind::Other(other),
    }
}

/// Reads a track's content encodings: whether its frames are encrypted, and the first
/// compression applied to them.
fn encodings(t: &mut Track, body: &[u8], at: u64) -> Result<(), Error> {
    for encoding in children(body, at) {
        let encoding = encoding?;
        if encoding.id != ids::CONTENT_ENCODING {
            continue;
        }
        let mut kind = 0;
        let mut compression = Compression {
            algorithm: 0,
            settings: Vec::new(),
            scope: 1,
        };
        for child in children(encoding.body, encoding.at) {
            let Child { id, body: b, at } = child?;
            match id {
                ids::CONTENT_ENCODING_TYPE => kind = uint(b, at)?,
                ids::CONTENT_ENCODING_SCOPE => compression.scope = uint(b, at)?,
                ids::CONTENT_COMPRESSION => compressed(&mut compression, b, at)?,
                _ => {}
            }
        }
        if kind == 1 {
            t.encrypted = true;
        } else if t.compression.is_none() {
            t.compression = Some(compression);
        } else {
            t.chained_compression = true;
        }
    }
    Ok(())
}

/// Reads a compression's algorithm and settings into `c`.
fn compressed(c: &mut Compression, body: &[u8], at: u64) -> Result<(), Error> {
    for child in children(body, at) {
        let Child { id, body: b, at } = child?;
        match id {
            ids::CONTENT_COMP_ALGO => c.algorithm = uint(b, at)?,
            ids::CONTENT_COMP_SETTINGS => c.settings = b.to_vec(),
            _ => {}
        }
    }
    Ok(())
}

fn addition(body: &[u8], at: u64) -> Result<BlockAddition, Error> {
    let mut a = BlockAddition {
        value: None,
        name: None,
        id_type: 0,
        extra_data: Vec::new(),
    };
    for child in children(body, at) {
        let Child { id, body: b, at } = child?;
        match id {
            ids::BLOCK_ADD_ID_VALUE => a.value = Some(uint(b, at)?),
            ids::BLOCK_ADD_ID_TYPE => a.id_type = uint(b, at)?,
            ids::BLOCK_ADD_ID_EXTRA_DATA => a.extra_data = b.to_vec(),
            // Not needed to read the file, so a name that isn't ASCII is dropped rather than
            // failing the track.
            ids::BLOCK_ADD_ID_NAME => a.name = string(b, at).ok(),
            _ => {}
        }
    }
    Ok(a)
}

#[cfg(test)]
mod tests;
