//! `pieria transcode FILE OUT --format mp4`: the whole stream as one MP4 file with its movie box
//! before the samples, as ffmpeg writes one with `+faststart` (Melete's offline copies).
//!
//! The samples are written to a file of their own beside OUT as they're encoded, a chunk of
//! video then a chunk of audio per segment; at the end, OUT is put together under a temporary
//! name (the file type, the movie box, then the samples copied after their header) and renamed
//! into place. The video counts 90 kHz ticks, each picture lasting until the next; the audio its
//! samples, its edit list skipping what comes before the first picture (the AAC encoder's
//! priming), so both start together.

use std::fs::File;
use std::io::{BufWriter, Seek, Write};
use std::path::{Path, PathBuf};

use pieria_fmp4::{WholeTrack, video_file_type, whole_movie};

use super::audio::{AudioSetup, FRAME};
use super::encoders::VideoCodec;
use super::hls::{Segment, VideoSetup, audio_track, ticks, video_track};
use super::output::{Leftovers, Output};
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
    /// Keyframes, numbered from 1.
    sync: Vec<u32>,
    /// Each chunk's offset in the samples' file, and its count of samples.
    chunks: Vec<(u64, u32)>,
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
    record: Option<Vec<u8>>,
    tables: [Table; 2],
    /// The first picture's time, and the first audio frame's in samples.
    first_ns: Option<i64>,
    first_audio: Option<i64>,
    /// The samples' file, removed if the run stops before OUT is in place.
    leftovers: Leftovers,
}

impl<'a> Mp4File<'a> {
    /// A file to be written at `path`.
    pub(crate) fn create(path: &'a Path) -> Result<Self, Failure> {
        let data_path = beside(path, ".samples.part");
        let data = File::create(&data_path).map_err(|e| write_failure(&e))?;
        let mut leftovers = Leftovers::default();
        leftovers.add(data_path.clone());
        Ok(Self {
            path,
            data: BufWriter::with_capacity(1 << 20, data),
            data_path,
            written: 0,
            video: None,
            audio: None,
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
        let (Some(video), Some(record)) = (self.video, self.record.clone()) else {
            return Err(Failure::new(5, "no picture was encoded"));
        };
        let video_setup = video_track(video, record).map_err(failure)?;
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
        let mut tracks = vec![WholeTrack {
            setup: &video_setup,
            sizes: &v.sizes,
            durations: &v.durations,
            sync: Some(&v.sync),
            chunks: &video_chunks,
            skip: 0,
            delay: 0,
            roll: None,
        }];
        if let (Some(setup), Some(audio)) = (&audio_setup, &self.audio) {
            // What comes before the first picture, the encoder's priming, is skipped; audio
            // that starts after it waits behind an empty edit.
            let start = ticks(self.first_ns.unwrap_or(0), audio.sample_rate);
            let lead = start.saturating_sub(self.first_audio.unwrap_or(start));
            let skip = lead.max(0);
            let delay = lead.saturating_neg().max(0);
            tracks.push(WholeTrack {
                setup,
                sizes: &a.sizes,
                durations: &a.durations,
                sync: None,
                chunks: &audio_chunks,
                skip: u64::try_from(skip).unwrap_or(0),
                delay: u64::try_from(delay).unwrap_or(0),
                roll: Some(-1),
            });
        }
        whole_movie(&tracks).map_err(failure)
    }

    /// The movie box for samples that start after `before` bytes and the box itself: its
    /// size depends on whether the offsets need 64 bits, which depends on its size, so it's
    /// worked out again until it stays the same.
    fn settled_movie(&self, before: u64) -> Result<Vec<u8>, Failure> {
        let mut moov = self.movie(0)?;
        // Each pass can only grow it, a track's offsets moving to 64 bits: two tracks settle
        // in three.
        for _ in 0..8 {
            let next = self.movie(before + moov.len() as u64)?;
            if next.len() == moov.len() {
                return Ok(next);
            }
            moov = next;
        }
        Err(Failure::new(5, "a movie box whose size doesn't settle"))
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

    fn write(&mut self, segment: &Segment<'_>, sets: &ParameterSets) -> Result<(), Failure> {
        if self.record.is_none() {
            let codec = self.video.map_or(VideoCodec::H264, |v| v.codec);
            self.record = Some(sets.record(codec).map_err(failure)?);
        }
        self.chunk(0, segment.pictures.len())?;
        for (i, p) in segment.pictures.iter().enumerate() {
            self.first_ns.get_or_insert(p.ns);
            let end = segment.pictures.get(i + 1).map_or(segment.end_ns, |n| n.ns);
            let duration = ticks(end, CLOCK).saturating_sub(ticks(p.ns, CLOCK)).max(0);
            if p.sample.keyframe
                && let Some(video) = self.tables.first_mut()
            {
                let number = u32::try_from(video.sizes.len() + 1).map_err(|_| too_large())?;
                video.sync.push(number);
            }
            let duration = u32::try_from(duration).map_err(|_| too_large())?;
            self.sample(0, &p.sample.data, duration)?;
        }
        self.chunk(1, segment.audio.len())?;
        for f in segment.audio {
            self.first_audio.get_or_insert(f.samples);
            self.sample(1, &f.data, FRAME)?;
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), Failure> {
        self.data.flush().map_err(|e| write_failure(&e))?;
        let ftyp = video_file_type(self.video.is_some_and(|v| v.codec == VideoCodec::H264));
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
        let moov = self.settled_movie((ftyp.len() + header.len()) as u64)?;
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
        std::fs::rename(&self.data_path, self.path).map_err(|e| write_failure(&e))?;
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
