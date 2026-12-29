//! Decoding a file's frames in order, on one thread or several (`docs/decisions/threads.md`).
//! A frame holds up to 27 seconds of sound, so few are held at once: a thread reads a frame only
//! once one of the buffers that decoded frames go in is free. There is one for each worker
//! and one for the frame being handed on, or fewer where frames are large.

use std::ops::ControlFlow;
use std::sync::mpsc;

use pieria_core::pipeline::{self, Feed};
use pieria_core::{Error, Limits, Source, Threads};

use crate::decoder::Decoder;
use crate::file::{File, Span, read_up_to};
use crate::pcm::{Samples, Unpacked};

/// Samples per channel handed on at a time.
const PIECE: usize = 4096;
/// What the decoded frames held at once may take, unless two of them take more: enough for four
/// workers at the insane level in CD quality.
const HELD: usize = 20 << 20;

/// A frame to decode: its data as read, how many of its bytes are before the frame, how many
/// samples per channel it has, and the buffer to decode it in.
struct Job {
    at: u64,
    data: Vec<u8>,
    skip: usize,
    samples: usize,
    out: Vec<u8>,
}

/// A frame decoded, its data's buffer kept for the next.
struct Done {
    result: Result<(), Error>,
    buffers: Buffers,
}

/// What a frame is read in, and what it's decoded in.
#[derive(Default)]
struct Buffers {
    data: Vec<u8>,
    out: Vec<u8>,
}

/// Decodes the Monkey's Audio file `file`, opened from `source`, from sample `from` of each
/// channel on, calling `each` with its samples in order, a piece at a time, until the file ends
/// or `each` says to stop, within `limits`. Frames decode on `threads` threads, or on the calling
/// thread with one. A frame that doesn't decode to its checksum is stepped over, and a file in
/// which none does gives the first one's error. Gives the frames decoded.
///
/// Channels come in the order the file has them, which for files made from WAV is that of the
/// bits of the channel mask.
pub fn each_block<S: Source + Sync + ?Sized>(
    source: &S,
    file: &File,
    limits: &Limits,
    threads: Threads,
    from: u64,
    mut each: impl FnMut(&Samples<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<u64, Error> {
    let mut out = Output {
        file,
        skip: usize::try_from(from % u64::from(file.info.frame_samples)).unwrap_or(0),
        unpacked: Unpacked::default(),
        decoded: 0,
        first_error: None,
    };
    let first = u32::try_from(from / u64::from(file.info.frame_samples)).unwrap_or(u32::MAX);
    if threads.get() > 1 && file.info.frames - first.min(file.info.frames) > 1 {
        let count = threads.get().min(file.info.frames as usize);
        let (free, buffers) = mpsc::channel();
        let frame = file.info.block_bytes() * file.info.frame_samples as usize;
        for _ in 0..(count + 1).min(HELD / frame).max(2) {
            // The receiver is right here.
            let _ = free.send(Buffers::default());
        }
        let ran = pipeline::ordered(
            Threads::new(count),
            move |feed| read(source, file, limits, first, &buffers, feed),
            || Decoder::new(&file.info),
            decode,
            |results| {
                for done in results {
                    let done = done?;
                    if out.hand_on(&done, &mut each)?.is_break() {
                        break;
                    }
                    // Reading may have ended.
                    let _ = free.send(done.buffers);
                }
                drop(free);
                Ok(())
            },
        );
        if let Ok(ended) = ran {
            ended?;
            return out.verdict();
        }
    }
    let mut decoder = Decoder::new(&file.info);
    let mut buffers = Buffers::default();
    let mut index = first;
    while let Some(span) = file.frame(index, limits) {
        let job = Job::read(source, file, limits, span?, buffers)?;
        let done = decode(&mut decoder, job);
        if out.hand_on(&done, &mut each)?.is_break() {
            break;
        }
        buffers = done.buffers;
        index += 1;
    }
    out.verdict()
}

/// Reads the frames from `index` on, each once a buffer is free.
fn read<S: Source + ?Sized>(
    source: &S,
    file: &File,
    limits: &Limits,
    mut index: u32,
    free: &mpsc::Receiver<Buffers>,
    feed: &mut Feed<'_, Job>,
) -> Result<(), Error> {
    while let Some(span) = file.frame(index, limits) {
        let Ok(buffers) = free.recv() else {
            break;
        };
        if !feed.send(Job::read(source, file, limits, span?, buffers)?) {
            break;
        }
        index += 1;
    }
    Ok(())
}

impl Job {
    /// Reads the frame at `span` into `buffers`. What the file has too little of fails as the
    /// frame is decoded.
    fn read<S: Source + ?Sized>(
        source: &S,
        file: &File,
        limits: &Limits,
        span: Span,
        buffers: Buffers,
    ) -> Result<Self, Error> {
        let Buffers { mut data, out } = buffers;
        limits.allocation((span.samples * file.info.block_bytes()) as u64, span.from)?;
        data.resize(span.len, 0);
        let got = read_up_to(source, span.from, &mut data)?;
        // A file cut in the middle of a word still ends in a whole one.
        data.get_mut(got..).unwrap_or_default().fill(0);
        data.truncate(got.next_multiple_of(4));
        Ok(Self {
            at: span.from,
            data,
            skip: span.skip,
            samples: span.samples,
            out,
        })
    }
}

fn decode(decoder: &mut Decoder, job: Job) -> Done {
    let Job {
        at,
        mut data,
        skip,
        samples,
        mut out,
    } = job;
    // The bytes of each word come highest first.
    for word in data.as_chunks_mut::<4>().0 {
        word.reverse();
    }
    let frame = data.get(skip..).unwrap_or_default();
    let result = decoder
        .frame(frame, samples, &mut out)
        .map_err(|e| match e {
            Error::Invalid { what, .. } => Error::Invalid { at, what },
            other => other,
        });
    Done {
        result,
        buffers: Buffers { data, out },
    }
}

/// Hands decoded frames on, and counts them.
struct Output<'a> {
    file: &'a File,
    /// Samples of the next frame to leave out, before the one asked for.
    skip: usize,
    unpacked: Unpacked,
    decoded: u64,
    first_error: Option<Error>,
}

impl Output<'_> {
    fn hand_on(
        &mut self,
        done: &Done,
        each: &mut impl FnMut(&Samples<'_>) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        let info = &self.file.info;
        let skip = std::mem::take(&mut self.skip) * info.block_bytes();
        if let Err(e) = &done.result {
            self.first_error.get_or_insert_with(|| e.clone());
            return Ok(ControlFlow::Continue(()));
        }
        self.decoded += 1;
        let bytes = done.buffers.out.get(skip..).unwrap_or_default();
        for piece in bytes.chunks(PIECE * info.block_bytes()) {
            if each(&self.unpacked.of(piece, info))?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// The frames decoded, or the first error where none was.
    fn verdict(self) -> Result<u64, Error> {
        match self.first_error {
            Some(e) if self.decoded == 0 => Err(e),
            _ => Ok(self.decoded),
        }
    }
}
