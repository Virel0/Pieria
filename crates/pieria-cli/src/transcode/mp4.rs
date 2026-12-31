//! `pieria transcode FILE OUT --format mp4`: the whole stream as one MP4 file with its movie box
//! before the samples, as ffmpeg writes one with `+faststart` (Melete's offline copies).
//!
//! The samples are written to a file of their own beside OUT as they're encoded, a chunk of
//! video then a chunk of audio per segment; at the end, OUT is put together under a temporary
//! name (the file type, the movie box, then the samples copied after their header) and renamed
//! into place. The video counts 90 kHz ticks, each picture lasting until the next, and those coded
//! in another order than they're shown in are decoded at a segment's times in order ([`order`]),
//! the edit list starting where the first is shown; the audio its
//! samples, its edit list skipping the AAC encoder's priming and what comes before the first
//! picture, so both start together, or the sound behind an empty edit where it starts later.

use std::fs::File;
use std::io::{BufWriter, Seek, Write};
use std::path::{Path, PathBuf};

use pieria_aac::encoder::DELAY;
use pieria_fmp4::{WholeTrack, file_type, whole_movie};

use super::audio::AudioSetup;
use super::encoders::VideoCodec;
use super::hls::{Segment, VideoSetup, audio_track, ticks, video_track};
use super::light;
use super::order;
use super::output::{Leftovers, Output};
use super::setup::Described;
use super::units::ParameterSets;
use crate::remux::output::write_failure;
use crate::{Failure, failure};

/// The video's clock.
const CLOCK: u32 = 90_000;

/// One track's sample tables as they grow.
#[derive(Debug, Default)]
struct Table {
    sizes: Vec<u32>,
    durations: Vec<u32>,
    /// How long after its decoding each picture is shown, or before it.
    shown: Vec<i32>,
    /// Whether each sample is a keyframe.
    sync: Vec<bool>,
    /// Each chunk's offset in the samples' file, and its count of samples.
    chunks: Vec<(u64, u32)>,
}

/// What the samples' file is named beside OUT, whose name it then takes.
const SAMPLES: &str = ".samples.part";

/// The files written beside `path` before it's there.
pub(crate) fn parts(path: &Path) -> Vec<PathBuf> {
    vec![beside(path, SAMPLES)]
}

/// An MP4 file being written.
pub(crate) struct Mp4File<'a> {
    path: &'a Path,
    /// The samples, as they're encoded.
    data: BufWriter<File>,
    data_path: PathBuf,
    written: u64,
    video: Option<VideoSetup>,
    audio: Option<AudioSetup>,
    /// What the pictures' samples stand for.
    described: Described,
    record: Option<Vec<u8>>,
    tables: [Table; 2],
    /// The first picture's time, and the first audio frame's in its track's ticks.
    first_ns: Option<i64>,
    first_audio: Option<i64>,
    /// The samples' file, removed if the run stops before OUT is in place.
    leftovers: Leftovers,
}

impl<'a> Mp4File<'a> {
    /// A file to be written at `path`.
    pub(crate) fn create(path: &'a Path) -> Result<Self, Failure> {
        let data_path = beside(path, SAMPLES);
        let data = crate::locked::create(&data_path).map_err(|e| write_failure(&e))?;
        let mut leftovers = Leftovers::default();
        leftovers.add(data_path.clone());
        Ok(Self {
            path,
            data: BufWriter::with_capacity(1 << 20, data),
            data_path,
            written: 0,
            video: None,
            audio: None,
            described: Described::default(),
            record: None,
            tables: [Table::default(), Table::default()],
            first_ns: None,
            first_audio: None,
            leftovers,
        })
    }

    /// Appends `bytes`, a sample of `track`, lasting `duration`.
    fn sample(&mut self, track: usize, bytes: &[u8], duration: u32) -> Result<(), Failure> {
        self.data.write_all(bytes).map_err(|e| write_failure(&e))?;
        let size = u32::try_from(bytes.len()).map_err(|_| too_large())?;
        self.written = self.written.saturating_add(bytes.len() as u64);
        if let Some(t) = self.tables.get_mut(track) {
            t.sizes.push(size);
            t.durations.push(duration);
        }
        Ok(())
    }

    /// Starts a chunk of `track` at the samples written so far.
    fn chunk(&mut self, track: usize, samples: usize) -> Result<(), Failure> {
        let count = u32::try_from(samples).map_err(|_| too_large())?;
        if let (Some(t), true) = (self.tables.get_mut(track), count > 0) {
            t.chunks.push((self.written, count));
        }
        Ok(())
    }

    /// The movie box, its chunks' offsets moved on by `data_at`.
    fn movie(&self, data_at: u64) -> Result<Vec<u8>, Failure> {
        self.with_tracks(data_at, |tracks| whole_movie(tracks).map_err(failure))
    }

    /// `then` given the tracks as the whole-file writer takes them, their chunks' offsets moved
    /// on by `data_at`.
    fn with_tracks<R>(
        &self,
        data_at: u64,
        then: impl FnOnce(&[WholeTrack<'_>]) -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        let (Some(video), Some(record)) = (self.video, self.record.clone()) else {
            return Err(Failure::new(5, "no picture was encoded"));
        };
        let mut video_setup = video_track(video, record).map_err(failure)?;
        video_setup.extra.extend(light::boxes(&self.described));
        let audio_setup = self
            .audio
            .as_ref()
            .map(audio_track)
            .transpose()
            .map_err(failure)?;
        let moved = |t: &Table| -> Vec<(u64, u32)> {
            t.chunks.iter().map(|&(at, n)| (at + data_at, n)).collect()
        };
        let [v, a] = &self.tables;
        let (video_chunks, audio_chunks) = (moved(v), moved(a));
        // Moved on so that none is shown before it's decoded, as the edit list makes up for.
        let sooner = v.shown.iter().map(|&s| s.saturating_neg()).max();
        let sooner = sooner.unwrap_or(0).max(0);
        let composition: Vec<i32> = v.shown.iter().map(|&s| s.saturating_add(sooner)).collect();
        let mut tracks = vec![WholeTrack {
            setup: &video_setup,
            sizes: &v.sizes,
            durations: &v.durations,
            composition: &composition,
            sync: &v.sync,
            chunks: &video_chunks,
            media_start: u64::try_from(sooner).unwrap_or(0),
            trim: 0,
            delay: 0,
            roll: None,
        }];
        if let (Some(setup), Some(audio)) = (&audio_setup, &self.audio) {
            // The edit skips the encoder's priming and whatever comes before the first
            // picture, and ends that much sooner; sound that starts after the picture waits
            // behind an empty edit for as long as it starts later.
            let start = ticks(self.first_ns.unwrap_or(0), audio.timescale());
            let lead = start.saturating_sub(self.first_audio.unwrap_or(start));
            // Copied frames and lossless ones say all there is to skip by their times.
            let priming = match &audio.described {
                None => i64::try_from(DELAY).unwrap_or(0),
                Some(_) => 0,
            };
            let aac = audio.described.as_ref().is_none_or(|d| d.aac);
            let skip = lead.max(priming);
            let delay = skip.saturating_sub(lead);
            tracks.push(WholeTrack {
                setup,
                sizes: &a.sizes,
                durations: &a.durations,
                composition: &[],
                sync: &[],
                chunks: &audio_chunks,
                media_start: u64::try_from(skip).unwrap_or(0),
                trim: u64::try_from(skip).unwrap_or(0),
                delay: u64::try_from(delay).unwrap_or(0),
                roll: aac.then_some(-1),
            });
        }
        then(&tracks)
    }
}

/// Moves the first `len` bytes of `file` up by `by`, from the end down, a `chunk` at a time,
/// so the file needs no second copy beside it.
fn shift_up(file: &mut File, len: u64, by: u64, chunk: usize) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    file.set_len(len + by)?;
    let mut buffer = vec![0u8; chunk.max(1)];
    let mut end = len;
    while end > 0 {
        let take = (end).min(buffer.len() as u64);
        let start = end - take;
        let piece = buffer.get_mut(..take as usize).unwrap_or_default();
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(piece)?;
        file.seek(SeekFrom::Start(start + by))?;
        file.write_all(piece)?;
        end = start;
    }
    Ok(())
}

impl Output for Mp4File<'_> {
    fn set_streams(&mut self, video: VideoSetup, audio: Option<AudioSetup>) {
        self.video = Some(video);
        self.audio = audio;
    }

    fn set_described(&mut self, described: Described) {
        self.described = described;
    }

    fn write(&mut self, segment: &Segment<'_>, sets: &ParameterSets) -> Result<(), Failure> {
        if self.record.is_none() {
            let codec = self.video.map_or(VideoCodec::H264, |v| v.codec);
            self.record = Some(sets.record(codec).map_err(failure)?);
        }
        self.chunk(0, segment.pictures.len())?;
        let shown = order::shown(segment.pictures);
        for (i, (p, &decoded)) in segment.pictures.iter().zip(&shown).enumerate() {
            self.first_ns.get_or_insert(p.ns);
            let end = shown.get(i + 1).copied().unwrap_or(segment.end_ns);
            let since = |ns| ticks(ns, CLOCK).saturating_sub(ticks(decoded, CLOCK));
            let duration = since(end).max(0);
            if let Some(video) = self.tables.first_mut() {
                video.sync.push(p.sample.keyframe);
                let after = i32::try_from(since(p.ns)).map_err(|_| too_large())?;
                video.shown.push(after);
            }
            let duration = u32::try_from(duration).map_err(|_| too_large())?;
            self.sample(0, &p.sample.data, duration)?;
        }
        self.chunk(1, segment.audio.len())?;
        let laid = self.audio.as_ref().and_then(|a| a.laid(segment.audio));
        if let Some((first, durations)) = laid {
            self.first_audio.get_or_insert(first);
            for (f, duration) in segment.audio.iter().zip(durations) {
                self.sample(1, &f.data, duration)?;
            }
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), Failure> {
        self.data.flush().map_err(|e| write_failure(&e))?;
        let ftyp = self.with_tracks(0, |tracks| Ok(file_type(tracks)))?;
        let wide = self.written > u64::from(u32::MAX) - 16;
        let header: &[u8] = &if wide {
            let mut h = 1u32.to_be_bytes().to_vec();
            h.extend_from_slice(b"mdat");
            h.extend_from_slice(&(self.written + 16).to_be_bytes());
            h
        } else {
            let size = u32::try_from(self.written + 8).map_err(|_| too_large())?;
            let mut h = size.to_be_bytes().to_vec();
            h.extend_from_slice(b"mdat");
            h
        };
        let boxes = (ftyp.len() + header.len()) as u64;
        let moov = crate::level::settle(2, boxes, |data_at| self.movie(data_at))?;
        // The samples move up in their own file to make room for what goes before them, so the
        // file is never on disk twice; then it takes OUT's place.
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.data_path)
            .map_err(|e| write_failure(&e))?;
        let before = (ftyp.len() + moov.len() + header.len()) as u64;
        shift_up(&mut file, self.written, before, 1 << 20).map_err(|e| write_failure(&e))?;
        file.seek(std::io::SeekFrom::Start(0))
            .map_err(|e| write_failure(&e))?;
        for bytes in [&ftyp[..], &moov, header] {
            file.write_all(bytes).map_err(|e| write_failure(&e))?;
        }
        file.flush().map_err(|e| write_failure(&e))?;
        drop(file);
        crate::locked::rename(&self.data_path, self.path).map_err(|e| write_failure(&e))?;
        self.leftovers.forget(&self.data_path);
        Ok(())
    }
}

/// `path` with `suffix` added to its name.
pub(crate) fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn too_large() -> Failure {
    Failure::new(5, "a sample or file larger than MP4's tables hold")
}

#[cfg(test)]
pub(crate) mod tests;
