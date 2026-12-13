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
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use pieria_fmp4::{WholeTrack, video_file_type, whole_movie};

use super::audio::{AudioSetup, FRAME};
use super::encoders::VideoCodec;
use super::hls::{Segment, VideoSetup, audio_track, ticks, video_track};
use super::output::Output;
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
}

impl<'a> Mp4File<'a> {
    /// A file to be written at `path`.
    pub(crate) fn create(path: &'a Path) -> Result<Self, Failure> {
        let data_path = beside(path, ".samples.part");
        let data = File::create(&data_path).map_err(|e| write_failure(&e))?;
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
            roll: None,
        }];
        if let (Some(setup), Some(audio)) = (&audio_setup, &self.audio) {
            // What comes before the first picture, the encoder's priming, is skipped.
            let start = ticks(self.first_ns.unwrap_or(0), audio.sample_rate);
            let skip = start
                .saturating_sub(self.first_audio.unwrap_or(start))
                .max(0);
            tracks.push(WholeTrack {
                setup,
                sizes: &a.sizes,
                durations: &a.durations,
                sync: None,
                chunks: &audio_chunks,
                skip: u64::try_from(skip).unwrap_or(0),
                roll: Some(-1),
            });
        }
        whole_movie(&tracks).map_err(failure)
    }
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
        let header = if wide { 16 } else { 8 };
        // The movie box's size changes only where offsets need 64 bits: work it out twice.
        let guess = self.movie(0)?.len() as u64;
        let mut moov = self.movie(ftyp.len() as u64 + guess + header)?;
        if moov.len() as u64 != guess {
            moov = self.movie(ftyp.len() as u64 + moov.len() as u64 + header)?;
        }
        let part = beside(self.path, ".part");
        let mut out =
            BufWriter::with_capacity(1 << 20, File::create(&part).map_err(|e| write_failure(&e))?);
        let mut put = |bytes: &[u8]| out.write_all(bytes).map_err(|e| write_failure(&e));
        put(&ftyp)?;
        put(&moov)?;
        if wide {
            put(&1u32.to_be_bytes())?;
            put(b"mdat")?;
            put(&(self.written + 16).to_be_bytes())?;
        } else {
            let size = u32::try_from(self.written + 8).map_err(|_| too_large())?;
            put(&size.to_be_bytes())?;
            put(b"mdat")?;
        }
        let mut data = File::open(&self.data_path).map_err(|e| write_failure(&e))?;
        std::io::copy(&mut data, &mut out).map_err(|e| write_failure(&e))?;
        out.flush().map_err(|e| write_failure(&e))?;
        drop(out);
        std::fs::rename(&part, self.path).map_err(|e| write_failure(&e))?;
        std::fs::remove_file(&self.data_path).map_err(|e| write_failure(&e))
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
