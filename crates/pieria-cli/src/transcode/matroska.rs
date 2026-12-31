//! `pieria transcode FILE OUT --format mkv`: the video encoded again, every audio and subtitle
//! track and attached file copied, into one Matroska file, as Melete's make-room compression
//! has ffmpeg write it (`-map 0:v:N -map 0:a? -map 0:s? -map 0:t? -c copy`). From Matroska
//! sources only.
//!
//! The encoded pictures go to a file of their own beside OUT as they come. At the end, OUT is
//! written under a temporary name through `pieria-mkv`'s writer: the source's description with
//! the video track's codec, record and size changed and its other video and data tracks left
//! out, its chapters, tags and attachments, then the copied tracks' frames as the source stores
//! them with the pictures put among them by time; then it's renamed into place.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use pieria_core::Limits;
use pieria_mkv::{AttachedFile, Contents, Frame, Lace, Matroska, Track, TrackKind, Writer};
use pieria_scale::Turn;

use super::audio::AudioSetup;
use super::encoders::VideoCodec;
use super::hls::{Segment, VideoSetup};
use super::light;
use super::mp4::beside;
use super::order;
use super::output::{Leftovers, Output};
use super::setup::Described;
use super::units::ParameterSets;
use crate::remux::output::write_failure;
use crate::{Failure, failure};

/// An encoded picture waiting in the pictures' file: when it's shown and decoded, in the file's
/// ticks, whether it's a keyframe, and its size.
#[derive(Debug, Clone, Copy)]
struct Stored {
    timestamp: i64,
    decoded: i64,
    keyframe: bool,
    size: u32,
}

/// A Matroska file being written.
pub(crate) struct MkvFile<'a> {
    source: super::Media<'a>,
    mkv: &'a Matroska,
    /// The video track being encoded again.
    video_number: u64,
    path: &'a Path,
    pictures: BufWriter<File>,
    pictures_path: PathBuf,
    stored: Vec<Stored>,
    video: Option<VideoSetup>,
    /// What the pictures' samples stand for.
    described: Described,
    record: Option<Vec<u8>>,
    /// How the pictures were turned, if they were.
    turn: Option<Turn>,
    /// The pictures' file and the file being written, removed if the run stops before OUT is
    /// in place.
    leftovers: Leftovers,
}

/// What the pictures' file and the file being written are named beside OUT.
const PICTURES: &str = ".pictures.part";
const PART: &str = ".part";

/// The files written beside `path` before it's there.
pub(crate) fn parts(path: &Path) -> Vec<PathBuf> {
    [PICTURES, PART].map(|name| beside(path, name)).into()
}

impl<'a> MkvFile<'a> {
    /// A file at `path` from `mkv`, read from `source`, its track `video_number` encoded again.
    pub(crate) fn create(
        (source, mkv): (super::Media<'a>, &'a Matroska),
        video_number: u64,
        path: &'a Path,
    ) -> Result<Self, Failure> {
        let pictures_path = beside(path, PICTURES);
        let pictures = crate::locked::create(&pictures_path).map_err(|e| write_failure(&e))?;
        let mut leftovers = Leftovers::default();
        leftovers.add(pictures_path.clone());
        Ok(Self {
            source,
            mkv,
            video_number,
            path,
            pictures: BufWriter::with_capacity(1 << 20, pictures),
            pictures_path,
            stored: Vec::new(),
            video: None,
            described: Described::default(),
            record: None,
            turn: None,
            leftovers,
        })
    }

    /// The same file, its pictures turned by `turn` before they were encoded.
    pub(crate) fn turned(self, turn: Option<Turn>) -> Self {
        Self { turn, ..self }
    }

    /// The tracks written: the video, described anew, then the source's audio and subtitle
    /// tracks as they are.
    fn tracks(&self, video: VideoSetup, record: Vec<u8>) -> Result<Vec<Track>, Failure> {
        let source = self
            .mkv
            .tracks
            .iter()
            .find(|t| t.number == self.video_number)
            .ok_or_else(|| Failure::new(5, "the video track went missing"))?;
        let mut encoded = Track {
            codec_id: match video.codec {
                VideoCodec::H264 => "V_MPEG4/ISO/AVC",
                VideoCodec::H265 => "V_MPEGH/ISO/HEVC",
                VideoCodec::Av1 => "V_AV1",
            }
            .to_owned(),
            codec_private: record,
            compression: None,
            encrypted: false,
            chained_compression: false,
            max_block_addition_id: 0,
            block_additions: Vec::new(),
            ..source.clone()
        };
        if let Some(v) = encoded.video.as_mut() {
            v.pixel_width = u64::from(video.size[0]);
            v.pixel_height = u64::from(video.size[1]);
            // Turned already, the pictures are shown as they're stored.
            if let Some(turn) = self.turn {
                v.projection = None;
                [v.display_width, v.display_height] =
                    turn.sides([v.display_width, v.display_height]);
            }
            // The display size keeps the source's shape where it gave one; else it follows the
            // stream's, at the stored height, as ffmpeg sizes it.
            if v.display_width.is_none() {
                let [width, height] = video.size.map(u64::from);
                let shown = video.aspect.map(|a| a.map(u64::from));
                // At least 1: a display size of 0 is none at all.
                v.display_width = shown.map(|[w, h]| ((width * w + h / 2) / h.max(1)).max(1));
                v.display_height = shown.map(|_| height);
            }
            // The source's colour stays where the pictures keep it; tone-mapped or given
            // another matrix, they're described by their codes alone.
            let kept = v.colour.as_ref().is_some_and(|c| {
                let codes = [
                    c.primaries,
                    c.transfer_characteristics,
                    c.matrix_coefficients,
                ];
                video.colour.map(|(c, _)| c.map(u64::from)) == Some(codes)
            });
            if !kept {
                v.colour = video.colour.map(|([p, t, m], full)| pieria_mkv::Colour {
                    matrix_coefficients: u64::from(m),
                    bits_per_channel: 0,
                    chroma_subsampling_horz: None,
                    chroma_subsampling_vert: None,
                    cb_subsampling_horz: None,
                    cb_subsampling_vert: None,
                    chroma_siting_horz: 0,
                    chroma_siting_vert: 0,
                    range: if full { 2 } else { 1 },
                    transfer_characteristics: u64::from(t),
                    primaries: u64::from(p),
                    max_cll: None,
                    max_fall: None,
                    mastering: None,
                });
            }
            if let Some(colour) = v.colour.as_mut() {
                light::fill(colour, &self.described);
            }
        }
        let mut tracks = vec![encoded];
        let copied = self
            .mkv
            .tracks
            .iter()
            .filter(|t| matches!(t.kind, TrackKind::Audio | TrackKind::Subtitle));
        for t in copied {
            if !pieria_mkv::restored(t) {
                return Err(Failure::new(
                    4,
                    "a track compressed or encrypted in a way Pieria doesn't undo",
                ));
            }
            tracks.push(Track {
                compression: None,
                ..t.clone()
            });
        }
        Ok(tracks)
    }

    /// Writes the file under a temporary name: the description, the attachments, then the
    /// frames.
    fn write_file(&mut self, part: &Path) -> Result<(), Failure> {
        let limits = Limits::default();
        let (Some(video), Some(record)) = (self.video, self.record.clone()) else {
            return Err(Failure::new(5, "no picture was encoded"));
        };
        let tracks = self.tracks(video, record)?;
        let mkv = self.mkv;
        let contents = Contents {
            timestamp_scale: mkv.info.timestamp_scale,
            title: mkv.title.as_deref(),
            date_utc_ns: mkv.date_utc_ns,
            duration_ns: mkv.info.duration_ns,
            segment_uuid: None,
            prev_uuid: None,
            next_uuid: None,
            tracks: &tracks,
            chapters: &mkv.chapters,
            tags: &mkv.tags,
        };
        let out = crate::locked::create(part).map_err(|e| write_failure(&e))?;
        let mut writer = Writer::new(out, &contents, &limits).map_err(write_error)?;
        for a in &mkv.attachments {
            let data = pieria_mkv::read_attachment(self.source, a, &limits).map_err(failure)?;
            let file = AttachedFile {
                uid: a.uid,
                name: &a.name,
                media_type: &a.media_type,
                description: a.description.as_deref(),
                data: &data,
            };
            writer.attach(&file).map_err(write_error)?;
        }
        self.frames(&mut writer, &tracks)?;
        writer.finish().map_err(write_error)?;
        Ok(())
    }

    /// Writes the copied tracks' frames as the source stores them, each picture before the
    /// first copied frame shown after it's decoded.
    fn frames(&mut self, writer: &mut Writer<File>, tracks: &[Track]) -> Result<(), Failure> {
        let limits = Limits::default();
        self.pictures.flush().map_err(|e| write_failure(&e))?;
        let read = File::open(&self.pictures_path).map_err(|e| write_failure(&e))?;
        let mut pictures = Pictures {
            read: BufReader::with_capacity(1 << 20, read),
            stored: &self.stored,
            next: 0,
            number: self.video_number,
        };
        let copied: Vec<u64> = tracks.iter().skip(1).map(|t| t.number).collect();
        let mut failed = None;
        let mut each = |frame: Frame| -> Result<(), Failure> {
            pictures.write_until(writer, Some(frame.timestamp))?;
            writer.frame(frame).map_err(write_error)
        };
        if !copied.is_empty() {
            pieria_mkv::each_frame(self.source, self.mkv, &copied, None, &limits, |frame| {
                Ok(match each(frame) {
                    Ok(()) => ControlFlow::Continue(()),
                    Err(f) => {
                        failed = Some(f);
                        ControlFlow::Break(())
                    }
                })
            })
            .map_err(failure)?;
        }
        if let Some(f) = failed {
            return Err(f);
        }
        pictures.write_until(writer, None)
    }
}

/// The encoded pictures, read back in order.
struct Pictures<'s> {
    read: BufReader<File>,
    stored: &'s [Stored],
    next: usize,
    number: u64,
}

impl Pictures<'_> {
    /// Writes the pictures decoded at or before `until`, or all that are left.
    fn write_until(
        &mut self,
        writer: &mut Writer<File>,
        until: Option<i64>,
    ) -> Result<(), Failure> {
        while let Some(&p) = self.stored.get(self.next) {
            if until.is_some_and(|t| p.decoded > t) {
                break;
            }
            let mut data = vec![0; p.size as usize];
            self.read
                .read_exact(&mut data)
                .map_err(|e| write_failure(&e))?;
            let frame = Frame {
                track: self.number,
                timestamp: p.timestamp,
                keyframe: p.keyframe,
                duration: None,
                lace: Lace { index: 0, count: 1 },
                discard_padding: None,
                additions: Vec::new(),
                data,
            };
            writer.frame(frame).map_err(write_error)?;
            self.next += 1;
        }
        Ok(())
    }
}

impl Output for MkvFile<'_> {
    fn set_streams(&mut self, video: VideoSetup, _audio: Option<AudioSetup>) {
        self.video = Some(video);
    }

    fn set_described(&mut self, described: Described) {
        self.described = described;
    }

    fn write(&mut self, segment: &Segment<'_>, sets: &ParameterSets) -> Result<(), Failure> {
        if self.record.is_none() {
            let codec = self.video.map_or(VideoCodec::H264, |v| v.codec);
            self.record = Some(sets.record(codec).map_err(failure)?);
        }
        let scale = i64::try_from(self.mkv.info.timestamp_scale.max(1)).unwrap_or(1_000_000);
        // Nanoseconds in the file's ticks, rounded to the nearest.
        let ticks = |ns: i64| (ns + scale / 2).div_euclid(scale);
        for (p, decoded) in segment.pictures.iter().zip(order::shown(segment.pictures)) {
            let data = &p.sample.data;
            self.pictures
                .write_all(data)
                .map_err(|e| write_failure(&e))?;
            self.stored.push(Stored {
                timestamp: ticks(p.ns),
                decoded: ticks(decoded),
                keyframe: p.sample.keyframe,
                size: u32::try_from(data.len())
                    .map_err(|_| Failure::new(5, "a picture too large"))?,
            });
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), Failure> {
        let part = beside(self.path, PART);
        self.leftovers.add(part.clone());
        self.write_file(&part)?;
        crate::locked::rename(&part, self.path).map_err(|e| write_failure(&e))?;
        self.leftovers.forget(&part);
        // The pictures' file goes with the leftovers.
        Ok(())
    }
}

fn write_error(e: pieria_mkv::WriteError) -> Failure {
    match e {
        pieria_mkv::WriteError::Input(e) => failure(e),
        pieria_mkv::WriteError::Output(kind) => {
            Failure::new(1, format!("can't write the output: {kind}"))
        }
    }
}

#[cfg(test)]
mod tests;
