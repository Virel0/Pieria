//! The levelled file's layout: the sound's channels and sample description, as the AAC
//! conversion makes them, and the samples of both tracks in chunks of up to a second each,
//! in order of their times, as ffmpeg interleaves them, so a player reading from the start finds
//! picture and sound together.

use std::fs::File;
use std::io::{BufWriter, Write};

use pieria_aac::encoder::{DELAY, Rate, Settings};
use pieria_core::{Error, Source, read_exact_at};
use pieria_downmix::Downmix;
use pieria_fmp4::setup::{esds, object_type};
use pieria_fmp4::{AudioCodec, SampleEntry, TrackSetup};

use super::video::Video;
use crate::{Failure, failure};

/// The media data box's header: 64-bit, so its size never decides the layout.
pub(super) const MDAT_HEADER: u64 = 16;

/// Samples per channel in an AAC frame.
const FRAME: usize = 1024;

/// The longest a chunk lasts, in seconds.
const CHUNK_SECONDS: f64 = 1.0;

/// The track ID the sound gets, after the video's (`video::VIDEO_ID`).
const AUDIO_ID: u32 = 2;

/// The fold and channel order the sound takes, as the AAC conversion takes them for its source.
pub(super) fn fold_and_order(speakers: &[u32]) -> Result<(Option<Downmix>, Vec<usize>), Failure> {
    crate::aac::fold_and_order(None, speakers)
}

/// The sound's track: AAC in `mp4a` with an `esds` whose peak is the bit rate asked for and
/// average the frames' own over `fed` samples, as the AAC conversion writes it.
pub(super) fn audio_setup(
    settings: &Settings,
    bytes: u64,
    fed: u64,
    bit_rate: u32,
) -> Result<TrackSetup, Error> {
    let rate = settings.sample_rate;
    let seconds = (fed.max(1) as f64) / f64::from(rate);
    let average = (bytes as f64 * 8.0 / seconds).round() as u32;
    let peak = match settings.rate {
        Rate::Constant(bits) | Rate::Average(bits) => bits,
        Rate::Quality(_) => bit_rate,
    };
    let config = settings.audio_specific_config();
    let esds = esds(
        AUDIO_ID as u16,
        object_type::AAC,
        peak,
        average,
        Some(&config),
    )?;
    Ok(TrackSetup {
        id: AUDIO_ID,
        timescale: rate,
        language: None,
        entry: SampleEntry::Audio {
            sample_rate: rate,
            channels: u16::from(settings.channels),
            sample_size: 16,
            codec: AudioCodec::Mp4a { esds },
        },
        extra: Vec::new(),
    })
}

/// The durations of `frames` AAC frames for `fed` samples: a frame each but the last, which
/// lasts what is left after the encoder's delay.
pub(super) fn audio_durations(frames: usize, fed: u64) -> Vec<u32> {
    let mut out = vec![FRAME as u32; frames];
    let earlier = (frames as u64).saturating_sub(1) * FRAME as u64;
    let last = (fed + DELAY as u64)
        .saturating_sub(earlier)
        .clamp(1, FRAME as u64);
    if let Some(l) = out.last_mut() {
        *l = last as u32;
    }
    out
}

/// Each track's chunks as (offset, samples): the video's, then the sound's.
pub(super) type Chunks = (Vec<(u64, u32)>, Vec<(u64, u32)>);

/// One chunk: its track (0 video, 1 sound), its first sample and how many it holds, its bytes.
#[derive(Debug, Clone, Copy)]
struct Chunk {
    track: usize,
    first: usize,
    count: u32,
    bytes: u64,
}

/// The chunks of both tracks, in the order they go in the file.
#[derive(Debug)]
pub(super) struct Plan {
    chunks: Vec<Chunk>,
    video_sizes: Vec<u32>,
    audio_sizes: Vec<u32>,
}

impl Plan {
    /// The chunks for `video` and sound frames of `audio_sizes` at `audio_rate`.
    pub(super) fn new(video: &Video, audio_sizes: &[u32], audio_rate: u32) -> Self {
        let timescale = video.setup.as_ref().map_or(1, |s| s.timescale).max(1);
        let video_times: Vec<f64> = video
            .times
            .iter()
            .map(|&t| t as f64 / f64::from(timescale))
            .collect();
        let audio_times: Vec<f64> = (0..audio_sizes.len())
            .map(|i| (i * FRAME) as f64 / f64::from(audio_rate.max(1)))
            .collect();
        let mut timed: Vec<(f64, Chunk)> = runs(0, &video_times, &video.sizes);
        timed.extend(runs(1, &audio_times, audio_sizes));
        // Stable: at equal times the picture goes first.
        timed.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self {
            chunks: timed.into_iter().map(|(_, c)| c).collect(),
            video_sizes: video.sizes.clone(),
            audio_sizes: audio_sizes.to_vec(),
        }
    }

    /// Each track's chunks, as (offset, samples), with the samples starting at `data_at`.
    pub(super) fn offsets(&self, data_at: u64) -> Chunks {
        let (mut video, mut audio) = (Vec::new(), Vec::new());
        let mut at = data_at;
        for c in &self.chunks {
            let list = if c.track == 0 { &mut video } else { &mut audio };
            list.push((at, c.count));
            at += c.bytes;
        }
        (video, audio)
    }

    /// Writes `ftyp`, `moov`, the media data box's header and every chunk to `out`: the video's
    /// samples read from `source` at `video_offsets`, the sound's from `audio`.
    pub(super) fn write<S: Source + ?Sized>(
        &self,
        source: &S,
        ftyp: &[u8],
        moov: &[u8],
        video_offsets: &[u64],
        audio: &[u8],
        out: File,
    ) -> Result<(), Failure> {
        let write_failure =
            |e: std::io::Error| Failure::new(1, format!("can't write the output: {}", e.kind()));
        let mut out = BufWriter::with_capacity(1 << 20, out);
        let payload: u64 = self.chunks.iter().map(|c| c.bytes).sum();
        out.write_all(ftyp).map_err(write_failure)?;
        out.write_all(moov).map_err(write_failure)?;
        out.write_all(&1u32.to_be_bytes()).map_err(write_failure)?;
        out.write_all(b"mdat").map_err(write_failure)?;
        out.write_all(&(payload + MDAT_HEADER).to_be_bytes())
            .map_err(write_failure)?;
        let mut total = 0usize;
        let audio_at: Vec<usize> = std::iter::once(0)
            .chain(self.audio_sizes.iter().map(|&size| {
                total += size as usize;
                total
            }))
            .collect();
        let mut buffer = Vec::new();
        for c in &self.chunks {
            for i in c.first..c.first + c.count as usize {
                if c.track == 0 {
                    let size = self.video_sizes.get(i).copied().unwrap_or(0) as usize;
                    let at = video_offsets.get(i).copied().unwrap_or(0);
                    buffer.resize(size, 0);
                    read_exact_at(source, at, &mut buffer).map_err(failure)?;
                    out.write_all(&buffer).map_err(write_failure)?;
                } else {
                    let (from, to) = (
                        audio_at.get(i).copied().unwrap_or(0),
                        audio_at.get(i + 1).copied().unwrap_or(0),
                    );
                    out.write_all(audio.get(from..to).unwrap_or_default())
                        .map_err(write_failure)?;
                }
            }
        }
        out.flush().map_err(write_failure)
    }
}

/// A track's samples at `times` (seconds) with `sizes`, as chunks of up to [`CHUNK_SECONDS`],
/// each with its start time.
fn runs(track: usize, times: &[f64], sizes: &[u32]) -> Vec<(f64, Chunk)> {
    let mut out: Vec<(f64, Chunk)> = Vec::new();
    for (i, (&t, &size)) in times.iter().zip(sizes).enumerate() {
        match out.last_mut() {
            Some((start, chunk)) if t - *start < CHUNK_SECONDS => {
                chunk.count += 1;
                chunk.bytes += u64::from(size);
            }
            _ => out.push((
                t,
                Chunk {
                    track,
                    first: i,
                    count: 1,
                    bytes: u64::from(size),
                },
            )),
        }
    }
    out
}
