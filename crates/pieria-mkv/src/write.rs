//! Writing Matroska files, from RFC 9559 (Matroska) and RFC 8794 (EBML).
//!
//! A [`Writer`] starts a file with what describes it ([`Contents`]: tracks, chapters, tags),
//! takes any attached files ([`AttachedFile`]), then the frames in the order they're to be
//! stored, and ends it with the cues. It lays the file out as
//! `docs/decisions/matroska-writer.md` records: a seek head, the information, tracks, chapters,
//! tags and attachments before the clusters; a cluster for each video keyframe, and at least
//! every five seconds; the cues after the clusters. The segment's and each cluster's sizes are
//! written as unknown and patched once known, and the attachments' grows with each file, so the
//! output must seek; a file cut short anywhere after its header still reads, up to its last
//! whole block. Frames are written as given, so the
//! same frames and description always give the same bytes.

use std::collections::HashSet;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};

use pieria_core::{Error, Limits};

use crate::{Frame, TrackKind, ids};

mod blocks;
mod copy;
mod cues;
mod element;
mod frames;
mod head;
mod languages;

pub use copy::{copy, copy_tracks};

use cues::Cue;
use element::{UNKNOWN_SIZE, as_u64, fixed_size};

/// The room kept for the seek head at the segment's start: its 5-byte header and six entries of
/// 21 bytes (info, tracks, chapters, tags, attachments, cues), each position in eight bytes.
const SEEK_HEAD_ROOM: u64 = 5 + 6 * SEEK_ENTRY;
const SEEK_ENTRY: u64 = 21;
/// How many bytes are gathered before they're written out.
const BUFFER: usize = 1 << 20;

/// What describes a Matroska file to be written.
#[derive(Debug, Clone, Copy)]
pub struct Contents<'a> {
    /// How many nanoseconds one tick of the frames' timestamps lasts: 1,000,000 for
    /// milliseconds, Matroska's usual tick.
    pub timestamp_scale: u64,
    /// The segment's title, if it has one.
    pub title: Option<&'a str>,
    /// When the segment was made, in nanoseconds from 2001-01-01T00:00:00 UTC, if known.
    pub date_utc_ns: Option<i64>,
    /// How long the segment lasts, in nanoseconds, if known beforehand (as when copying a file
    /// that says). Otherwise the writer gives where the last frame ends, each lasting its
    /// block's duration, its track's default duration, or failing both, as long as the gap
    /// before it.
    pub duration_ns: Option<u64>,
    /// The segment's UUID, if it has one (as when copying a file that does, so linked segments
    /// still find it); none is made up.
    pub segment_uuid: Option<[u8; 16]>,
    /// The UUID of the segment that plays before this one, if it's linked to one.
    pub prev_uuid: Option<[u8; 16]>,
    /// The UUID of the segment that plays after this one, if it's linked to one.
    pub next_uuid: Option<[u8; 16]>,
    /// The tracks, each with a number of its own. Frames are written as given, so no track may
    /// say its frames are compressed or encrypted in the file. A track without a UID, or with
    /// one an earlier track has, is given one no track has.
    pub tracks: &'a [Track],
    /// The chapter editions; may be empty.
    pub chapters: &'a [crate::Edition],
    /// The tags; may be empty.
    pub tags: &'a [crate::Tag],
}

use crate::Track;

/// A file to attach, such as a subtitle font.
#[derive(Debug, Clone, Copy)]
pub struct AttachedFile<'a> {
    /// Its unique ID, not zero.
    pub uid: u64,
    /// Its file name.
    pub name: &'a str,
    /// Its media type, such as `font/ttf`.
    pub media_type: &'a str,
    /// What it is, if anything is said.
    pub description: Option<&'a str>,
    /// Its bytes.
    pub data: &'a [u8],
}

/// Why a Matroska file couldn't be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// What was given can't be written, or the file it came from couldn't be read.
    Input(Error),
    /// Writing the output failed.
    Output(io::ErrorKind),
}

impl From<Error> for WriteError {
    fn from(e: Error) -> Self {
        Self::Input(e)
    }
}

impl From<io::Error> for WriteError {
    fn from(e: io::Error) -> Self {
        Self::Output(e.kind())
    }
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input(e) => e.fmt(f),
            Self::Output(kind) => write!(f, "writing the output failed: {kind}"),
        }
    }
}

impl std::error::Error for WriteError {}

/// A Matroska file being written to an output that can seek.
#[derive(Debug)]
pub struct Writer<W: Write + Seek> {
    out: Out<W>,
    limits: Limits,
    /// Nanoseconds per tick.
    scale: u64,
    /// Ticks in five seconds: no cluster lasts longer.
    cluster_ticks: i64,
    /// Where the segment's data starts; positions inside the segment count from here.
    segment_at: u64,
    /// Where the segment's size, the seek head's room and the duration's room are.
    segment_size_at: u64,
    duration_at: u64,
    /// The top-level elements written, for the seek head: each ID and its position.
    seeks: Vec<(u32, u64)>,
    tracks: Vec<TrackState>,
    /// The open cluster's first audio keyframe of each audio track, cued when it closes unless
    /// a video keyframe in it was.
    audio_cues: Vec<Cue>,
    /// The open Attachments element's size field and data, until the first frame.
    attachments: Option<(u64, u64)>,
    started: bool,
    cluster: Option<Cluster>,
    cues: Vec<Cue>,
    /// The frames of a lace not yet complete.
    pending: Vec<Frame>,
    /// How long the segment lasts, if given; else when the last frame ends, in ticks.
    duration_ns: Option<u64>,
    end_ticks: f64,
    /// Bytes reused for each block's header and the rest of its group.
    scratch: Vec<u8>,
    rest: Vec<u8>,
}

/// What the writer keeps about a track.
#[derive(Debug)]
struct TrackState {
    number: u64,
    kind: TrackKind,
    default_duration_ns: Option<u64>,
    /// The timestamp of the track's last block.
    last: Option<i64>,
    /// The cluster the track was last cued in, by position.
    cued_in: Option<u64>,
    /// The highest BlockAddID the track gives, raised to the highest its frames' additions
    /// have, and where its room for the MaxBlockAdditionID element is.
    max_addition: u64,
    max_addition_given: u64,
    max_addition_at: u64,
}

/// The open cluster.
#[derive(Debug, Clone, Copy)]
struct Cluster {
    /// Where its ID starts, and where its data starts.
    at: u64,
    data_at: u64,
    timestamp: i64,
    /// Whether it holds a video block yet, and a cued video keyframe.
    video: bool,
    video_cued: bool,
}

impl<W: Write + Seek> Writer<W> {
    /// Starts a Matroska file at `out`'s position, with what `contents` describes; within
    /// `limits` (nesting, and the cues kept until the end).
    pub fn new(out: W, contents: &Contents<'_>, limits: &Limits) -> Result<Self, WriteError> {
        let scale = contents.timestamp_scale;
        if scale == 0 {
            return Err(invalid("a timestamp scale of zero").into());
        }
        let mut tracks = track_states(contents.tracks)?;
        let mut out = Out::new(out)?;
        let mut buf = Vec::new();
        head::ebml_header(&mut buf)?;
        element::id(&mut buf, ids::SEGMENT);
        let segment_size_at = out.at.saturating_add(as_u64(buf.len()));
        buf.extend_from_slice(&UNKNOWN_SIZE);
        let segment_at = out.at.saturating_add(as_u64(buf.len()));
        element::void(&mut buf, SEEK_HEAD_ROOM)?;
        let mut seeks = Vec::new();
        let mut top = |buf: &mut Vec<u8>, id: u32| {
            seeks.push((id, as_u64(buf.len()).saturating_sub(segment_at - out.at)));
        };
        top(&mut buf, ids::INFO);
        head::info(&mut buf, contents)?;
        let duration_at =
            (out.at.saturating_add(as_u64(buf.len()))).saturating_sub(head::DURATION_ROOM);
        top(&mut buf, ids::TRACKS);
        let rooms = head::tracks(&mut buf, contents.tracks, &track_uids(contents.tracks))?;
        for (state, room) in tracks.iter_mut().zip(rooms) {
            state.max_addition_at = out.at.saturating_add(room);
        }
        if contents.chapters.iter().any(|e| !e.chapters.is_empty()) {
            top(&mut buf, ids::CHAPTERS);
            head::chapters(&mut buf, contents.chapters, limits)?;
        }
        if contents.tags.iter().any(|t| !t.simple_tags.is_empty()) {
            top(&mut buf, ids::TAGS);
            head::tags(&mut buf, contents.tags, limits)?;
        }
        out.put(&buf)?;
        Ok(Self {
            out,
            limits: *limits,
            scale,
            cluster_ticks: i64::try_from(5_000_000_000 / scale)
                .unwrap_or(i64::MAX)
                .max(1),
            segment_at,
            segment_size_at,
            duration_at,
            seeks,
            audio_cues: Vec::new(),
            tracks,
            attachments: None,
            started: false,
            cluster: None,
            cues: Vec::new(),
            pending: Vec::new(),
            duration_ns: contents.duration_ns,
            end_ticks: 0.0,
            scratch: Vec::new(),
            rest: Vec::new(),
        })
    }

    /// Attaches a file. Attachments come before the first frame.
    pub fn attach(&mut self, file: &AttachedFile<'_>) -> Result<(), WriteError> {
        if self.started {
            return Err(invalid("an attachment after the first frame").into());
        }
        if file.uid == 0 {
            return Err(invalid("an attachment with an ID of zero").into());
        }
        if self.attachments.is_none() {
            // Its size is known at every step, as RFC 9559 allows an unknown size only for a
            // segment or a cluster: none at first, then each file's once it's whole.
            self.seeks
                .push((ids::ATTACHMENTS, self.relative(self.out.at)));
            let mut buf = Vec::new();
            element::id(&mut buf, ids::ATTACHMENTS);
            let size_at = self.out.at.saturating_add(as_u64(buf.len()));
            buf.extend_from_slice(&fixed_size(0)?);
            self.out.put(&buf)?;
            self.attachments = Some((size_at, self.out.at));
        }
        let mut meta = Vec::new();
        if let Some(description) = file.description {
            element::utf8(&mut meta, ids::FILE_DESCRIPTION, description)?;
        }
        element::utf8(&mut meta, ids::FILE_NAME, file.name)?;
        element::string(&mut meta, ids::FILE_MEDIA_TYPE, file.media_type)?;
        element::uint(&mut meta, ids::FILE_UID, file.uid)?;
        element::head(&mut meta, ids::FILE_DATA, as_u64(file.data.len()))?;
        let size = as_u64(meta.len()).saturating_add(as_u64(file.data.len()));
        let mut buf = Vec::new();
        element::head(&mut buf, ids::ATTACHED_FILE, size)?;
        self.out.put(&buf)?;
        self.out.put(&meta)?;
        self.out.put(file.data)?;
        if let Some((size_at, data_at)) = self.attachments {
            let size = fixed_size(self.out.at.saturating_sub(data_at))?;
            self.out.patch(size_at, &size)?;
        }
        Ok(())
    }

    /// Ends the file: the last cluster closed, the cues written, and the sizes, the duration and
    /// the seek head filled in. Gives the output back.
    pub fn finish(mut self) -> Result<W, WriteError> {
        if !self.pending.is_empty() {
            return Err(invalid("a lace cut short").into());
        }
        self.close_attachments();
        self.close_cluster()?;
        self.write_cues()?;
        for t in self
            .tracks
            .iter()
            .filter(|t| t.max_addition > t.max_addition_given)
        {
            self.out
                .patch(t.max_addition_at, &head::max_addition(t.max_addition)?)?;
        }
        let ticks = match self.duration_ns {
            Some(ns) => ns as f64 / self.scale as f64,
            None => self.end_ticks,
        };
        if ticks > 0.0 && ticks.is_finite() {
            let duration = head::duration(ticks)?;
            self.out.patch(self.duration_at, &duration)?;
        }
        let mut seek_head = Vec::new();
        element::master(&mut seek_head, ids::SEEK_HEAD, |m| {
            self.seeks.iter().try_for_each(|&(id, at)| {
                element::master(m, ids::SEEK, |s| {
                    let mut target = Vec::new();
                    element::id(&mut target, id);
                    element::bytes(s, ids::SEEK_ID, &target)?;
                    element::bytes(s, ids::SEEK_POSITION, &at.to_be_bytes())
                })
            })
        })?;
        let room = SEEK_HEAD_ROOM.saturating_sub(as_u64(seek_head.len()));
        if room > 0 {
            element::void(&mut seek_head, room)?;
        }
        self.out.patch(self.segment_at, &seek_head)?;
        let size = fixed_size(self.out.at.saturating_sub(self.segment_at))?;
        self.out.patch(self.segment_size_at, &size)?;
        self.out.finish()
    }

    /// `at`, a position in the output, from the start of the segment's data.
    fn relative(&self, at: u64) -> u64 {
        at.saturating_sub(self.segment_at)
    }

    /// Ends the attachments, whose size is already written, at the first frame.
    fn close_attachments(&mut self) {
        self.attachments = None;
    }

    fn close_cluster(&mut self) -> Result<(), WriteError> {
        if let Some(cluster) = self.cluster.take() {
            let size = fixed_size(self.out.at.saturating_sub(cluster.data_at))?;
            self.out.patch(cluster.at.saturating_add(4), &size)?;
            if !cluster.video_cued {
                let count = as_u64(self.cues.len().saturating_add(self.audio_cues.len()));
                self.limits.elements(count, 0)?;
                self.cues.append(&mut self.audio_cues);
            }
            self.audio_cues.clear();
        }
        Ok(())
    }

    /// Writes the cues, by time, the points of one time together.
    fn write_cues(&mut self) -> Result<(), WriteError> {
        if self.cues.is_empty() {
            return Ok(());
        }
        self.cues.sort_by_key(|c| c.time);
        self.seeks.push((ids::CUES, self.relative(self.out.at)));
        // Measured first, so the element has its size from the start, as RFC 9559 allows an
        // unknown size only for a segment or a cluster.
        let mut buf = Vec::new();
        let mut size = 0u64;
        for same in self.cues.chunk_by(|a, b| a.time == b.time) {
            buf.clear();
            cues::point(&mut buf, same)?;
            size = size.saturating_add(as_u64(buf.len()));
        }
        buf.clear();
        element::head(&mut buf, ids::CUES, size)?;
        self.out.put(&buf)?;
        for same in self.cues.chunk_by(|a, b| a.time == b.time) {
            buf.clear();
            cues::point(&mut buf, same)?;
            self.out.put(&buf)?;
        }
        Ok(())
    }
}

/// Each track's UID, all different and none zero: its own where it has one that no track before
/// it took, else the first number from its track number up that no track's own UID is, so tags
/// naming a UID still find the track that had it.
fn track_uids(tracks: &[Track]) -> Vec<u64> {
    let claimed: HashSet<u64> = tracks.iter().filter_map(|t| t.uid).collect();
    let mut given = HashSet::with_capacity(tracks.len());
    let mut uids = Vec::with_capacity(tracks.len());
    for t in tracks {
        let uid = match t.uid.filter(|&u| u != 0 && !given.contains(&u)) {
            Some(own) => own,
            None => {
                let mut next = t.number.max(1);
                while claimed.contains(&next) || given.contains(&next) {
                    next = next.checked_add(1).unwrap_or(1);
                }
                next
            }
        };
        given.insert(uid);
        uids.push(uid);
    }
    uids
}

/// What the writer keeps of `tracks`, which must each have a number, a different one.
fn track_states(tracks: &[Track]) -> Result<Vec<TrackState>, Error> {
    let mut states: Vec<TrackState> = Vec::with_capacity(tracks.len());
    for t in tracks {
        if t.number == 0 || states.iter().any(|s| s.number == t.number) {
            return Err(invalid("a track numbered zero, or two with one number"));
        }
        states.push(TrackState {
            number: t.number,
            kind: t.kind,
            default_duration_ns: t.default_duration_ns,
            last: None,
            cued_in: None,
            max_addition: t.max_block_addition_id,
            max_addition_given: t.max_block_addition_id,
            max_addition_at: 0,
        });
    }
    Ok(states)
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

/// The output, buffered, and where the writer is in it.
#[derive(Debug)]
struct Out<W: Write + Seek> {
    file: BufWriter<W>,
    at: u64,
}

impl<W: Write + Seek> Out<W> {
    fn new(mut file: W) -> io::Result<Self> {
        let at = file.stream_position()?;
        Ok(Self {
            file: BufWriter::with_capacity(BUFFER, file),
            at,
        })
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)?;
        self.at = self.at.saturating_add(as_u64(bytes.len()));
        Ok(())
    }

    /// Overwrites the bytes at `at`, already written, with `bytes`.
    fn patch(&mut self, at: u64, bytes: &[u8]) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(at))?;
        self.file.write_all(bytes)?;
        self.file.seek(SeekFrom::Start(self.at))?;
        Ok(())
    }

    fn finish(mut self) -> Result<W, WriteError> {
        self.file.flush()?;
        self.file
            .into_inner()
            .map_err(|e| WriteError::Output(e.error().kind()))
    }
}

#[cfg(test)]
mod tests;
