//! What comes before the clusters: the EBML header (RFC 8794, section 11.2), and the segment's
//! information, tracks, chapters and tags (RFC 9559, sections 5.1.2, 5.1.4, 5.1.7 and 5.1.8).
//! An optional element whose value is its default is left out. Written always, default or not:
//! a track's language and default flag, an audio track's sampling frequency and channels, a
//! chapter title's language, and a tag's default flag. ffmpeg, observed as a black box, takes a
//! tag without the flag as not the default.

use pieria_core::{Error, Limits};

use super::element::{as_u64, bytes, flag, float, head, master, string, uint, utf8, void};
use super::{Contents, languages};
use crate::ids;
use crate::media::{mastering_value_ok, pose_ok};
use crate::{Audio, BlockAddition, Chapter, ChapterTitle, Colour, Edition, Interlacing};
use crate::{Mastering, Projection};
use crate::{SimpleTag, Tag, TagValue, Track, TrackKind, Video};

/// The Matroska version the writer's elements need: 4, for BCP 47 languages, the track flags
/// RFC 9559 added and block addition mappings.
const DOC_TYPE_VERSION: u64 = 4;
/// The version a reader must know: 2, for SimpleBlocks.
const DOC_TYPE_READ_VERSION: u64 = 2;
/// The name written as the muxing and the writing application, which RFC 9559 requires.
const APP: &str = "pieria";
/// The bytes Info's Duration takes once known: a 2-byte ID, a 1-byte size and an 8-byte float.
pub(crate) const DURATION_ROOM: u64 = 11;

/// Appends the EBML header.
pub(crate) fn ebml_header(out: &mut Vec<u8>) -> Result<(), Error> {
    master(out, ids::EBML, |h| {
        uint(h, ids::EBML_VERSION, 1)?;
        uint(h, ids::EBML_READ_VERSION, 1)?;
        uint(h, ids::EBML_MAX_ID_LENGTH, 4)?;
        uint(h, ids::EBML_MAX_SIZE_LENGTH, 8)?;
        string(h, ids::DOC_TYPE, "matroska")?;
        uint(h, ids::DOC_TYPE_VERSION, DOC_TYPE_VERSION)?;
        uint(h, ids::DOC_TYPE_READ_VERSION, DOC_TYPE_READ_VERSION)
    })
}

/// Appends the segment's information, with its title, date and segment links where given, its
/// last [`DURATION_ROOM`] bytes a void element where the duration goes once the last frame is
/// in.
pub(crate) fn info(out: &mut Vec<u8>, contents: &Contents<'_>) -> Result<(), Error> {
    master(out, ids::INFO, |i| {
        uint(i, ids::TIMESTAMP_SCALE, contents.timestamp_scale)?;
        if let Some(title) = contents.title {
            utf8(i, ids::TITLE, title)?;
        }
        if let Some(date) = contents.date_utc_ns {
            // A date element is eight bytes, or none (RFC 8794, section 7.6).
            bytes(i, ids::DATE_UTC, &date.to_be_bytes())?;
        }
        let links = [
            (ids::SEGMENT_UUID, contents.segment_uuid),
            (ids::PREV_UUID, contents.prev_uuid),
            (ids::NEXT_UUID, contents.next_uuid),
        ];
        for (id, link) in links {
            if let Some(link) = link {
                uuid(i, id, &link)?;
            }
        }
        utf8(i, ids::MUXING_APP, APP)?;
        utf8(i, ids::WRITING_APP, APP)?;
        void(i, DURATION_ROOM)
    })
}

/// The Duration element filling the room [`info`] left, `ticks` long.
pub(crate) fn duration(ticks: f64) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    float(&mut out, ids::DURATION, ticks)?;
    Ok(out)
}

/// Appends the track list, each track with its UID from `uids`. Gives where in `out` each
/// track's [`MAX_ADDITION_ROOM`] bytes for its MaxBlockAdditionID are.
pub(crate) fn tracks(out: &mut Vec<u8>, tracks: &[Track], uids: &[u64]) -> Result<Vec<u64>, Error> {
    let mut list = Vec::new();
    let mut rooms = Vec::with_capacity(tracks.len());
    for (t, &uid) in tracks.iter().zip(uids) {
        let mut e = Vec::new();
        let room = entry(&mut e, t, uid)?;
        head(&mut list, ids::TRACK_ENTRY, as_u64(e.len()))?;
        rooms.push(as_u64(list.len()).saturating_add(room));
        list.extend_from_slice(&e);
    }
    head(out, ids::TRACKS, as_u64(list.len()))?;
    let at = as_u64(out.len());
    out.extend_from_slice(&list);
    Ok(rooms.into_iter().map(|r| at.saturating_add(r)).collect())
}

/// The bytes a track keeps for its MaxBlockAdditionID: its 2-byte ID, a 1-byte size and an
/// 8-byte value, so a higher ID than the track gives, found among the frames' additions, can be
/// patched in at the end. A track that gives none keeps a void element there instead.
pub(crate) const MAX_ADDITION_ROOM: u64 = 11;

/// The MaxBlockAdditionID element filling a track's [`MAX_ADDITION_ROOM`] bytes.
pub(crate) fn max_addition(id: u64) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    bytes(&mut out, ids::MAX_BLOCK_ADDITION_ID, &id.to_be_bytes())?;
    Ok(out)
}

/// Appends a track's entry; gives where its MaxBlockAdditionID room is in `e`.
fn entry(e: &mut Vec<u8>, t: &Track, uid: u64) -> Result<u64, Error> {
    if t.compression.is_some() || t.encrypted || t.chained_compression {
        return Err(Error::Unsupported {
            at: 0,
            what: "a track compressed or encrypted in the file, as frames are written as given",
        });
    }
    uint(e, ids::TRACK_NUMBER, t.number)?;
    uint(e, ids::TRACK_UID, uid)?;
    uint(e, ids::TRACK_TYPE, kind(t.kind))?;
    string(e, ids::CODEC_ID, &t.codec_id)?;
    if !t.codec_private.is_empty() {
        bytes(e, ids::CODEC_PRIVATE, &t.codec_private)?;
    }
    if let Some(name) = &t.name {
        utf8(e, ids::NAME, name)?;
    }
    language(e, ids::LANGUAGE, ids::LANGUAGE_BCP47, &t.language)?;
    flags(e, t)?;
    if let Some(ns) = t.default_duration_ns {
        uint(e, ids::DEFAULT_DURATION, ns)?;
    }
    if t.codec_delay_ns != 0 {
        uint(e, ids::CODEC_DELAY, t.codec_delay_ns)?;
    }
    if t.seek_pre_roll_ns != 0 {
        uint(e, ids::SEEK_PRE_ROLL, t.seek_pre_roll_ns)?;
    }
    if let Some(v) = &t.video {
        master(e, ids::VIDEO, |m| video(m, v))?;
    }
    if let Some(a) = &t.audio {
        master(e, ids::AUDIO, |m| audio(m, a))?;
    }
    let room = as_u64(e.len());
    match t.max_block_addition_id {
        0 => void(e, MAX_ADDITION_ROOM)?,
        id => e.extend_from_slice(&max_addition(id)?),
    }
    t.block_additions
        .iter()
        .try_for_each(|a| master(e, ids::BLOCK_ADDITION_MAPPING, |m| addition(m, a)))?;
    Ok(room)
}

fn kind(kind: TrackKind) -> u64 {
    match kind {
        TrackKind::Video => 1,
        TrackKind::Audio => 2,
        TrackKind::Complex => 3,
        TrackKind::Logo => 16,
        TrackKind::Subtitle => 17,
        TrackKind::Buttons => 18,
        TrackKind::Control => 32,
        TrackKind::Metadata => 33,
        TrackKind::Other(n) => n,
    }
}

fn flags(e: &mut Vec<u8>, t: &Track) -> Result<(), Error> {
    if !t.enabled {
        flag(e, ids::FLAG_ENABLED, false)?;
    }
    flag(e, ids::FLAG_DEFAULT, t.default)?;
    if t.forced {
        flag(e, ids::FLAG_FORCED, true)?;
    }
    let told = [
        (ids::FLAG_HEARING_IMPAIRED, t.hearing_impaired),
        (ids::FLAG_VISUAL_IMPAIRED, t.visual_impaired),
        (ids::FLAG_TEXT_DESCRIPTIONS, t.text_descriptions),
        (ids::FLAG_ORIGINAL, t.original),
        (ids::FLAG_COMMENTARY, t.commentary),
    ];
    told.into_iter()
        .filter_map(|(id, value)| Some((id, value?)))
        .try_for_each(|(id, value)| flag(e, id, value))
}

fn video(m: &mut Vec<u8>, v: &Video) -> Result<(), Error> {
    uint(m, ids::PIXEL_WIDTH, v.pixel_width)?;
    uint(m, ids::PIXEL_HEIGHT, v.pixel_height)?;
    if let Some(w) = v.display_width {
        uint(m, ids::DISPLAY_WIDTH, w)?;
    }
    if let Some(h) = v.display_height {
        uint(m, ids::DISPLAY_HEIGHT, h)?;
    }
    if v.display_unit != 0 {
        uint(m, ids::DISPLAY_UNIT, v.display_unit)?;
    }
    match v.interlacing {
        Interlacing::Interlaced => uint(m, ids::FLAG_INTERLACED, 1)?,
        Interlacing::Progressive => uint(m, ids::FLAG_INTERLACED, 2)?,
        Interlacing::Undetermined => {}
    }
    if v.stereo_mode != 0 {
        uint(m, ids::STEREO_MODE, v.stereo_mode)?;
    }
    if let Some(c) = &v.colour {
        master(m, ids::COLOUR, |m| colour(m, c))?;
    }
    match &v.projection {
        Some(p) => master(m, ids::PROJECTION, |m| projection(m, p)),
        None => Ok(()),
    }
}

/// Appends a colour's code points and HDR metadata, leaving out each code point that's RFC
/// 9559's default (2, unspecified, for the matrix, transfer and primaries; 0 for the bits, the
/// chroma siting and the range).
fn colour(m: &mut Vec<u8>, c: &Colour) -> Result<(), Error> {
    let points = [
        (ids::MATRIX_COEFFICIENTS, c.matrix_coefficients, 2),
        (ids::BITS_PER_CHANNEL, c.bits_per_channel, 0),
        (ids::CHROMA_SITING_HORZ, c.chroma_siting_horz, 0),
        (ids::CHROMA_SITING_VERT, c.chroma_siting_vert, 0),
        (ids::RANGE, c.range, 0),
        (ids::TRANSFER_CHARACTERISTICS, c.transfer_characteristics, 2),
        (ids::PRIMARIES, c.primaries, 2),
    ];
    for (id, value, default) in points {
        if value != default {
            uint(m, id, value)?;
        }
    }
    let told = [
        (ids::CHROMA_SUBSAMPLING_HORZ, c.chroma_subsampling_horz),
        (ids::CHROMA_SUBSAMPLING_VERT, c.chroma_subsampling_vert),
        (ids::CB_SUBSAMPLING_HORZ, c.cb_subsampling_horz),
        (ids::CB_SUBSAMPLING_VERT, c.cb_subsampling_vert),
        (ids::MAX_CLL, c.max_cll),
        (ids::MAX_FALL, c.max_fall),
    ];
    for (id, value) in told {
        if let Some(value) = value {
            uint(m, id, value)?;
        }
    }
    match &c.mastering {
        Some(d) => master(m, ids::MASTERING_METADATA, |m| mastering(m, d)),
        None => Ok(()),
    }
}

/// Appends each value of the mastering display the file gave.
fn mastering(m: &mut Vec<u8>, d: &Mastering) -> Result<(), Error> {
    let values = [
        (ids::PRIMARY_R_CHROMATICITY_X, d.red_x),
        (ids::PRIMARY_R_CHROMATICITY_Y, d.red_y),
        (ids::PRIMARY_G_CHROMATICITY_X, d.green_x),
        (ids::PRIMARY_G_CHROMATICITY_Y, d.green_y),
        (ids::PRIMARY_B_CHROMATICITY_X, d.blue_x),
        (ids::PRIMARY_B_CHROMATICITY_Y, d.blue_y),
        (ids::WHITE_POINT_CHROMATICITY_X, d.white_x),
        (ids::WHITE_POINT_CHROMATICITY_Y, d.white_y),
        (ids::LUMINANCE_MAX, d.luminance_max),
        (ids::LUMINANCE_MIN, d.luminance_min),
    ];
    for (id, value) in values {
        let Some(value) = value else {
            continue;
        };
        if !mastering_value_ok(id, value) {
            return Err(invalid(
                "a mastering display chromaticity outside 0 to 1, or a luminance below 0 or not finite",
            ));
        }
        float(m, id, value)?;
    }
    Ok(())
}

/// Appends a projection, leaving out its type and rotations where they're RFC 9559's defaults
/// (rectangular, and +0.0 degrees).
fn projection(m: &mut Vec<u8>, p: &Projection) -> Result<(), Error> {
    if p.kind != 0 {
        uint(m, ids::PROJECTION_TYPE, p.kind)?;
    }
    if !p.private.is_empty() {
        bytes(m, ids::PROJECTION_PRIVATE, &p.private)?;
    }
    let poses = [
        (ids::PROJECTION_POSE_YAW, p.yaw),
        (ids::PROJECTION_POSE_PITCH, p.pitch),
        (ids::PROJECTION_POSE_ROLL, p.roll),
    ];
    if !poses.iter().all(|&(id, degrees)| pose_ok(id, degrees)) {
        return Err(invalid(
            "a projection's pitch outside -90 to 90 degrees, or its yaw or roll outside -180 to 180",
        ));
    }
    poses
        .into_iter()
        .filter(|(_, degrees)| degrees.to_bits() != 0)
        .try_for_each(|(id, degrees)| float(m, id, degrees))
}

/// Appends a UUID, which RFC 9559 rules out being all zeros.
fn uuid(out: &mut Vec<u8>, id: u32, uuid: &[u8; 16]) -> Result<(), Error> {
    if *uuid == [0; 16] {
        return Err(invalid("a UUID of all zeros"));
    }
    bytes(out, id, uuid)
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

fn audio(m: &mut Vec<u8>, a: &Audio) -> Result<(), Error> {
    float(m, ids::SAMPLING_FREQUENCY, a.sampling_frequency)?;
    if let Some(rate) = a.output_sampling_frequency {
        float(m, ids::OUTPUT_SAMPLING_FREQUENCY, rate)?;
    }
    uint(m, ids::CHANNELS, a.channels)?;
    match a.bit_depth {
        Some(bits) => uint(m, ids::BIT_DEPTH, bits),
        None => Ok(()),
    }
}

fn addition(m: &mut Vec<u8>, a: &BlockAddition) -> Result<(), Error> {
    if let Some(value) = a.value {
        uint(m, ids::BLOCK_ADD_ID_VALUE, value)?;
    }
    if let Some(name) = &a.name {
        string(m, ids::BLOCK_ADD_ID_NAME, name)?;
    }
    uint(m, ids::BLOCK_ADD_ID_TYPE, a.id_type)?;
    if a.extra_data.is_empty() {
        return Ok(());
    }
    bytes(m, ids::BLOCK_ADD_ID_EXTRA_DATA, &a.extra_data)
}

/// Appends a language: an ISO 639-2 code (three lower-case letters) as Matroska's older element
/// alone; any other tag in the newer BCP 47 element. The older element, which RFC 9559 defines as
/// ISO 639-2, then gets the tag's first part where that's three letters (`yue` of `yue-HK`), its
/// ISO 639-2/B code where it's an ISO 639-1 code (`eng` for `en-US`, `chi` for `zh-Hant`), and
/// otherwise `und`.
fn language(out: &mut Vec<u8>, older: u32, bcp47: u32, tag: &str) -> Result<(), Error> {
    if tag.len() == 3 && tag.bytes().all(|b| b.is_ascii_lowercase()) {
        return string(out, older, tag);
    }
    let primary = tag
        .split('-')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let letters = primary.bytes().all(|b| b.is_ascii_lowercase());
    let code = match primary.len() {
        3 if letters => primary.as_str(),
        2 => languages::iso639_2(&primary).unwrap_or("und"),
        _ => "und",
    };
    string(out, older, code)?;
    string(out, bcp47, tag)
}

/// Appends the chapters, leaving out editions without any (RFC 9559 requires one at least).
pub(crate) fn chapters(
    out: &mut Vec<u8>,
    editions: &[Edition],
    limits: &Limits,
) -> Result<(), Error> {
    master(out, ids::CHAPTERS, |list| {
        for e in editions.iter().filter(|e| !e.chapters.is_empty()) {
            master(list, ids::EDITION_ENTRY, |m| {
                if let Some(uid) = e.uid {
                    uint(m, ids::EDITION_UID, uid)?;
                }
                if e.default {
                    flag(m, ids::EDITION_FLAG_DEFAULT, true)?;
                }
                if e.ordered {
                    flag(m, ids::EDITION_FLAG_ORDERED, true)?;
                }
                e.chapters.iter().try_for_each(|c| atom(m, c, 1, limits))
            })?;
        }
        Ok(())
    })
}

fn atom(out: &mut Vec<u8>, c: &Chapter, depth: u32, limits: &Limits) -> Result<(), Error> {
    limits.depth(depth, 0)?;
    master(out, ids::CHAPTER_ATOM, |m| {
        uint(m, ids::CHAPTER_UID, c.uid)?;
        uint(m, ids::CHAPTER_TIME_START, c.start_ns)?;
        if let Some(end) = c.end_ns {
            uint(m, ids::CHAPTER_TIME_END, end)?;
        }
        if c.hidden {
            flag(m, ids::CHAPTER_FLAG_HIDDEN, true)?;
        }
        if let Some(link) = &c.segment_uuid {
            uuid(m, ids::CHAPTER_SEGMENT_UUID, link)?;
        }
        c.titles.iter().try_for_each(|t| title(m, t))?;
        let deeper = depth.saturating_add(1);
        c.chapters
            .iter()
            .try_for_each(|c| atom(m, c, deeper, limits))
    })
}

fn title(out: &mut Vec<u8>, t: &ChapterTitle) -> Result<(), Error> {
    master(out, ids::CHAPTER_DISPLAY, |m| {
        utf8(m, ids::CHAP_STRING, &t.text)?;
        language(m, ids::CHAP_LANGUAGE, ids::CHAP_LANGUAGE_BCP47, &t.language)
    })
}

/// Appends the tags, leaving out any without a simple tag (RFC 9559 requires one at least).
pub(crate) fn tags(out: &mut Vec<u8>, tags: &[Tag], limits: &Limits) -> Result<(), Error> {
    master(out, ids::TAGS, |list| {
        for t in tags.iter().filter(|t| !t.simple_tags.is_empty()) {
            master(list, ids::TAG, |m| {
                master(m, ids::TARGETS, |targets| target_list(targets, t))?;
                t.simple_tags
                    .iter()
                    .try_for_each(|s| simple(m, s, 1, limits))
            })?;
        }
        Ok(())
    })
}

fn target_list(out: &mut Vec<u8>, t: &Tag) -> Result<(), Error> {
    if t.target_type_value != 50 {
        uint(out, ids::TARGET_TYPE_VALUE, t.target_type_value)?;
    }
    if let Some(name) = &t.target_type {
        string(out, ids::TARGET_TYPE, name)?;
    }
    let lists = [
        (ids::TAG_TRACK_UID, &t.track_uids),
        (ids::TAG_EDITION_UID, &t.edition_uids),
        (ids::TAG_CHAPTER_UID, &t.chapter_uids),
        (ids::TAG_ATTACHMENT_UID, &t.attachment_uids),
    ];
    for (id, uids) in lists {
        uids.iter().try_for_each(|&uid| uint(out, id, uid))?;
    }
    Ok(())
}

fn simple(out: &mut Vec<u8>, s: &SimpleTag, depth: u32, limits: &Limits) -> Result<(), Error> {
    limits.depth(depth, 0)?;
    master(out, ids::SIMPLE_TAG, |m| {
        utf8(m, ids::TAG_NAME, &s.name)?;
        // As the source has them: readers that know only the older language, and those that take
        // a tag without the flag as not default, name the tag by them.
        if let Some(older) = &s.older_language {
            string(m, ids::TAG_LANGUAGE, older)?;
        }
        if s.language != s.older_language.as_deref().unwrap_or("und") {
            string(m, ids::TAG_LANGUAGE_BCP47, &s.language)?;
        }
        if s.default_flag.is_some() || !s.default {
            flag(m, ids::TAG_DEFAULT, s.default)?;
        }
        match &s.value {
            TagValue::String(text) => utf8(m, ids::TAG_STRING, text)?,
            TagValue::Binary(data) => bytes(m, ids::TAG_BINARY, data)?,
            TagValue::None => {}
        }
        let deeper = depth.saturating_add(1);
        s.children
            .iter()
            .try_for_each(|c| simple(m, c, deeper, limits))
    })
}
