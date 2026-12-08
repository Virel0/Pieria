//! Decoding a FLAC file's frames on several threads at once (`docs/decisions/threads.md`). FLAC
//! frames are independent: each holds all it needs, header to CRC. A reading thread finds where
//! each frame ends without decoding it, by the next frame header whose CRC-16 closes the bytes
//! before it, and hands each frame's bytes to a worker; the calling thread runs [`each_block`]'s
//! own loop, taking each worker's block in place of decoding the frame where it starts at the
//! place the loop is at. Anything else (a frame a worker couldn't decode, junk between frames,
//! a frame where the reading thread guessed wrong) the loop decodes itself, so the blocks, the
//! MD5, the bytes skipped and the errors are those of one thread, whatever the reading thread
//! and the workers made of the file.
//!
//! [`each_block`]: crate::each_block

use std::ops::ControlFlow;
use std::sync::Mutex;

use pieria_core::pipeline::{self, Feed};
use pieria_core::{Error, Limits, Source, Threads};
use pieria_headers::flac::StreamInfo;

use crate::crc::crc16;
use crate::file::{Ahead, Decoded, FlacFile, matches_stream, next_sync, run, starts_frame};
use crate::frame::{Block, FrameDecoder};
use crate::header::parse_header;
use crate::window::Window;

/// The most spare buffers of each kind kept for reuse.
const SPARE: usize = 64;

/// How many bytes of frames make a job: a few frames, so a worker isn't woken for each, while
/// the jobs in hand, about three for each worker, stay small beside the rest of the job.
const JOB_BYTES: usize = 32 * 1024;

/// How many samples, all channels counted, may make a job at most, past its last frame: a few
/// frames' worth, so frames that compress well (silence) can't make a job's blocks large.
const JOB_SAMPLES: usize = 32 * 1024;

/// Decodes every frame of the FLAC file `file` describes on `threads` threads, as
/// [`each_block`](crate::each_block) does on one: the same blocks in the same order to `each`,
/// on the calling thread, and the same result. With one thread, or if threads can't be
/// started, it is `each_block`. The source is read twice over, by the reading thread and by the
/// calling thread.
pub fn each_block_threaded<S: Source + Sync + ?Sized>(
    source: &S,
    file: &FlacFile,
    limits: &Limits,
    threads: Threads,
    verify_md5: bool,
    mut each: impl FnMut(&Block) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    if threads.get() > 1 {
        let spare = Spare::default();
        let info = file.info;
        let ran = pipeline::ordered(
            threads,
            |feed| split(source, file, limits, &spare, feed),
            || FrameDecoder::new(Some(info), *limits),
            |decoder, job| decode(decoder, &info, job, &spare),
            |results| {
                let mut ahead = Taken {
                    results,
                    job: Vec::new().into_iter(),
                    current: None,
                    spare: &spare,
                    done: false,
                };
                run(source, file, limits, verify_md5, &mut ahead, &mut each)
            },
        );
        // Only threads that couldn't start fail the pipeline itself; then one thread does it.
        if let Ok(decoded) = ran {
            return decoded;
        }
    }
    run(
        source,
        file,
        limits,
        verify_md5,
        &mut crate::file::NoneAhead,
        &mut each,
    )
}

/// Frames for a worker to decode: their bytes one after another, and where each starts in the
/// file and ends in `bytes`.
#[derive(Default)]
struct Job {
    bytes: Vec<u8>,
    frames: Vec<(u64, usize)>,
    /// The frames' samples, all channels counted, as their headers give them.
    samples: usize,
}

/// What a worker made of a job: each frame's place in the file, and its block if the frame
/// decoded and matched the stream.
type Done = std::vec::IntoIter<(u64, Option<Frame>)>;

/// A decoded block, owned, and how many bytes its frame took.
struct Frame {
    sample_rate: u32,
    bits_per_sample: u8,
    channels: u8,
    len: usize,
    samples: Vec<i32>,
    took: usize,
}

/// Buffers handed back for reuse: frames' bytes for the reading thread, blocks' samples for the
/// workers.
#[derive(Default)]
struct Spare {
    bytes: Mutex<Vec<Vec<u8>>>,
    samples: Mutex<Vec<Vec<i32>>>,
}

impl Spare {
    fn take<T>(kept: &Mutex<Vec<Vec<T>>>) -> Vec<T> {
        let mut kept = kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.pop().unwrap_or_default()
    }

    fn give<T>(kept: &Mutex<Vec<Vec<T>>>, buffer: Vec<T>) {
        let mut kept = kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if kept.len() < SPARE {
            kept.push(buffer);
        }
    }
}

/// The reading thread: finds each frame's bytes and hands them on, several frames to a job. It
/// reads as the calling thread does, through a window within `limits`; where it can't tell
/// where a frame ends, it steps on to the next sync code, and leaves that stretch to the calling
/// thread.
fn split<S: Source + ?Sized>(
    source: &S,
    file: &FlacFile,
    limits: &Limits,
    spare: &Spare,
    feed: &mut Feed<'_, Job>,
) -> Result<(), Error> {
    let mut window = Window::new(source, file.audio_at, limits);
    let mut job = Job::default();
    loop {
        window.fill()?;
        let data = window.data();
        if data.is_empty() {
            break;
        }
        let Ok(header) = parse_header(data) else {
            window.advance(next_sync(data));
            continue;
        };
        let longest = longest_frame(&file.info, header.block_size, header.stereo.channels());
        match frame_end(data, header.len, window.at_end()) {
            Some(end) => {
                if job.frames.is_empty() {
                    job.bytes = Spare::take(&spare.bytes);
                    job.bytes.clear();
                }
                job.bytes
                    .extend_from_slice(data.get(..end).unwrap_or_default());
                job.frames.push((window.position(), job.bytes.len()));
                job.samples += header.block_size as usize * usize::from(header.stereo.channels());
                window.advance(end);
                let full = job.bytes.len() >= JOB_BYTES || job.samples >= JOB_SAMPLES;
                if full && !feed.send(std::mem::take(&mut job)) {
                    return Ok(());
                }
            }
            None if !window.at_end() && data.len() < longest => window.grow()?,
            None => window.advance(next_sync(data)),
        }
    }
    if !job.frames.is_empty() {
        feed.send(job);
    }
    Ok(())
}

/// Where the frame `data` starts with ends, its header `header_len` bytes long: before the next
/// frame header whose CRC-16 closes the bytes before it, or at the end of `data` if that is the
/// end of the file and the CRC-16 closes it there.
fn frame_end(data: &[u8], header_len: usize, at_end: bool) -> Option<usize> {
    let closes = |end: usize| {
        let (Some(body), Some(&[a, b])) = (data.get(..end.checked_sub(2)?), data.get(end - 2..end))
        else {
            return None;
        };
        Some(crc16(body) == u16::from_be_bytes([a, b]))
    };
    let mut at = header_len;
    let next_ff = |from: usize| data.get(from..)?.iter().position(|&b| b == 0xFF);
    while let Some(i) = next_ff(at + 1) {
        at += 1 + i;
        let next = data.get(at..).unwrap_or_default();
        if starts_frame(next) && parse_header(next).is_ok() && closes(at) == Some(true) {
            return Some(at);
        }
    }
    (at_end && closes(data.len()) == Some(true)).then_some(data.len())
}

/// The most bytes a frame of `block_size` samples of `channels` channels should take: every
/// subframe verbatim, a bit more for a side channel, and headers. A frame longer than this is
/// left to the calling thread rather than read ahead for.
fn longest_frame(info: &StreamInfo, block_size: u32, channels: u8) -> usize {
    let bits = u64::from(info.bits_per_sample.max(8)) + 1;
    let body = u64::from(block_size) * u64::from(channels) * bits / 8;
    usize::try_from(body + 64 * u64::from(channels) + 64).unwrap_or(usize::MAX)
}

/// A worker: decodes a job's frames, keeping each block that matches the stream.
fn decode(decoder: &mut FrameDecoder, info: &StreamInfo, job: Job, spare: &Spare) -> Done {
    let mut start = 0;
    let mut done = Vec::with_capacity(job.frames.len());
    for &(at, end) in &job.frames {
        let bytes = job.bytes.get(start..end).unwrap_or_default();
        start = end;
        done.push((at, decode_one(decoder, info, bytes, spare)));
    }
    Spare::give(&spare.bytes, job.bytes);
    done.into_iter()
}

/// The block the frame `bytes` holds, if it decodes and matches the stream.
fn decode_one(
    decoder: &mut FrameDecoder,
    info: &StreamInfo,
    bytes: &[u8],
    spare: &Spare,
) -> Option<Frame> {
    let (block, took) = decoder.decode(bytes).ok()?;
    matches_stream(&block, info).ok()?;
    let (sample_rate, bits_per_sample, channels, len) = (
        block.sample_rate,
        block.bits_per_sample,
        block.channels,
        block.len,
    );
    let mut samples = Spare::take(&spare.samples);
    decoder.swap_samples(&mut samples);
    Some(Frame {
        sample_rate,
        bits_per_sample,
        channels,
        len,
        samples,
        took,
    })
}

/// The calling thread's view of the workers' results, in the file's order.
struct Taken<'a, I> {
    results: I,
    /// The frames of the job being taken that the loop hasn't gone past.
    job: Done,
    /// The frame the loop has reached or not yet reached.
    current: Option<(u64, Option<Frame>)>,
    spare: &'a Spare,
    /// Whether the results have ended, or a thread failed: the loop decodes the rest itself.
    done: bool,
}

impl<I: Iterator<Item = Result<Done, Error>>> Taken<'_, I> {
    /// The frame at `at`, after passing those before it, if it was decoded ahead.
    fn reach(&mut self, at: u64) -> Option<&Frame> {
        loop {
            match &self.current {
                Some((from, _)) if *from >= at => break,
                // A frame the loop went past, decoding or skipping itself.
                Some(_) => {
                    if let Some((_, Some(frame))) = self.current.take() {
                        Spare::give(&self.spare.samples, frame.samples);
                    }
                }
                None if self.done => return None,
                None => {
                    self.current = self.job.next();
                    if self.current.is_none() {
                        match self.results.next() {
                            Some(Ok(job)) => self.job = job,
                            // The reading thread's errors are the loop's to meet itself.
                            Some(Err(_)) | None => self.done = true,
                        }
                    }
                }
            }
        }
        match &self.current {
            Some((from, frame)) if *from == at => frame.as_ref(),
            _ => None,
        }
    }
}

impl<I: Iterator<Item = Result<Done, Error>>> Ahead for Taken<'_, I> {
    fn frame(&mut self, at: u64) -> Option<(Block<'_>, usize)> {
        let frame = self.reach(at)?;
        let block = Block {
            sample_rate: frame.sample_rate,
            bits_per_sample: frame.bits_per_sample,
            channels: frame.channels,
            len: frame.len,
            samples: frame
                .samples
                .get(..frame.len * usize::from(frame.channels))?,
        };
        Some((block, frame.took))
    }
}

#[cfg(test)]
mod tests;
