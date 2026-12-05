//! FLAC in Ogg (RFC 9639, 10.1): the first packet of a logical stream is 0x7F, `FLAC`, a
//! mapping version, the number of header packets to follow (0 if unknown), then the native
//! `fLaC` marker and STREAMINFO; after the other metadata blocks, a packet each, every packet is
//! one frame. A metadata block's first byte can't be 0xFF (type 127 is forbidden), and a frame's
//! is, so the headers end at the first packet that starts with 0xFF. Frames don't depend on each
//! other, so a batch of them is decoded on several threads, then handed out in order.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_headers::flac::{StreamInfo, parse_header};
use pieria_ogg::{OggReader, flac_stream_start};

use crate::file::{Decoded, Md5Check, matches_stream};
use crate::frame::{Block, FrameDecoder};
use crate::md5::{BlockMd5, Md5};

/// How many frames are decoded at once.
const BATCH: usize = 64;

/// A decoded frame, held until its turn: its rate, depth, channels, length and samples.
type Held = Result<(u32, u8, u8, usize), Error>;

/// Decodes the first FLAC stream of the Ogg file in `source`, calling `each` with every frame's
/// block of audio in order until the stream ends or `each` says to stop, within `limits`, and
/// with `verify_md5` checks the audio against STREAMINFO's MD5. Batches of frames are decoded on
/// `threads` threads, or as many as the machine runs at once up to eight. A frame that doesn't
/// decode, or whose channels, bit depth or rate differ from STREAMINFO's, is an error, as in a
/// native file; pages that aren't sound are skipped by the Ogg reader and counted in `skipped`.
/// Other streams, and FLAC streams chained after the first, are passed over.
pub fn each_ogg_block<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    verify_md5: bool,
    threads: Option<usize>,
    mut each: impl FnMut(&Block) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let threads = threads
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(8)))
        .max(1);
    let mut reader = OggReader::new(source, *limits);
    let mut stream: Option<Stream> = None;
    let mut md5 = verify_md5.then(Md5::new);
    let mut samples = 0u64;
    let mut ended = false;
    while let Some(p) = reader.next_packet()? {
        let Some(s) = stream.as_mut() else {
            if let Some(start) = flac_stream_start(p.data).filter(|_| p.first) {
                stream = Some(Stream::new(
                    p.serial,
                    parse_header(start)?,
                    *limits,
                    threads,
                ));
            }
            continue;
        };
        if p.serial != s.serial {
            continue;
        }
        s.audio = s.audio || p.data.first() == Some(&0xFF);
        if !s.audio {
            continue;
        }
        limits.allocation((s.bytes.len() + p.data.len()) as u64, p.page_at)?;
        s.bytes.extend_from_slice(p.data);
        s.ends.push((s.bytes.len(), p.page_at));
        ended = p.last;
        if s.ends.len() >= BATCH || ended {
            let stop = s.flush(&mut md5, &mut samples, &mut each)?;
            if stop {
                return Ok(Decoded {
                    samples,
                    skipped: reader.skipped(),
                    md5: Md5Check::NotChecked,
                });
            }
        }
        if ended {
            break;
        }
    }
    let Some(mut s) = stream else {
        return Err(Error::Invalid {
            at: 0,
            what: "an Ogg file without a FLAC stream",
        });
    };
    if s.flush(&mut md5, &mut samples, &mut each)? {
        md5 = None;
    }
    let info = s.info;
    let complete = ended || info.total_samples.is_some_and(|t| t == samples);
    let md5 = match md5.map(Md5::finish) {
        _ if info.md5 == [0; 16] => Md5Check::NotStored,
        Some(digest) if complete && digest == info.md5 => Md5Check::Matches,
        Some(_) if complete => Md5Check::Differs,
        _ => Md5Check::NotChecked,
    };
    Ok(Decoded {
        samples,
        skipped: reader.skipped(),
        md5,
    })
}

/// The FLAC stream being decoded, and the frames waiting.
struct Stream {
    serial: u32,
    info: StreamInfo,
    /// Whether its frames have started.
    audio: bool,
    /// One decoder per thread, each frame's samples, and how each went.
    decoders: Vec<FrameDecoder>,
    samples: Vec<Vec<i32>>,
    held: Vec<Held>,
    /// The frames waiting, one after another, with where each ends and its page.
    bytes: Vec<u8>,
    ends: Vec<(usize, u64)>,
}

impl Stream {
    fn new(serial: u32, info: StreamInfo, limits: Limits, threads: usize) -> Self {
        Self {
            serial,
            info,
            audio: false,
            decoders: vec![FrameDecoder::new(Some(info), limits); threads],
            samples: Vec::new(),
            held: Vec::new(),
            bytes: Vec::new(),
            ends: Vec::new(),
        }
    }

    /// Decodes the frames waiting and hands them to `each` in order; says whether it asked to
    /// stop.
    fn flush(
        &mut self,
        md5: &mut Option<Md5>,
        samples: &mut u64,
        each: &mut impl FnMut(&Block) -> Result<ControlFlow<()>, Error>,
    ) -> Result<bool, Error> {
        let mut frames = Vec::with_capacity(self.ends.len());
        let mut from = 0;
        for &(end, _) in &self.ends {
            frames.push(self.bytes.get(from..end).unwrap_or_default());
            from = end;
        }
        self.samples.resize_with(frames.len(), Vec::new);
        self.held.clear();
        self.held.resize_with(frames.len(), || Ok((0, 0, 0, 0)));
        let threads = self.decoders.len().min(frames.len()).max(1);
        let per = frames.len().div_ceil(threads).max(1);
        let info = self.info;
        let jobs = frames
            .chunks(per)
            .zip(self.samples.chunks_mut(per))
            .zip(self.held.chunks_mut(per))
            .zip(self.decoders.iter_mut());
        std::thread::scope(|scope| {
            for (((frames, samples), held), decoder) in jobs {
                let job = move || {
                    for ((frame, out), held) in frames.iter().zip(samples).zip(held) {
                        *held = decode(decoder, frame, &info, out);
                    }
                };
                if threads == 1 {
                    job();
                } else {
                    scope.spawn(job);
                }
            }
        });
        for ((held, out), &(_, page)) in self.held.iter().zip(&self.samples).zip(&self.ends) {
            let (sample_rate, bits_per_sample, channels, len) =
                held.clone().map_err(|e| place(e, page))?;
            let block = Block {
                sample_rate,
                bits_per_sample,
                channels,
                len,
                samples: out,
            };
            if let Some(md5) = md5.as_mut() {
                block.update_md5(md5);
            }
            *samples += len as u64;
            if each(&block)?.is_break() {
                return Ok(true);
            }
        }
        self.bytes.clear();
        self.ends.clear();
        Ok(false)
    }
}

/// Decodes `frame` and copies its samples into `out`.
fn decode(decoder: &mut FrameDecoder, frame: &[u8], info: &StreamInfo, out: &mut Vec<i32>) -> Held {
    let (block, _) = decoder.decode(frame)?;
    matches_stream(&block, info)?;
    out.clear();
    out.extend_from_slice(block.samples);
    Ok((
        block.sample_rate,
        block.bits_per_sample,
        block.channels,
        block.len,
    ))
}

/// An error in a frame on the page at byte `at` of the file, placed there.
fn place(e: Error, at: u64) -> Error {
    match e {
        Error::Truncated { .. } => Error::Truncated { at },
        Error::Invalid { what, .. } => Error::Invalid { at, what },
        Error::Unsupported { what, .. } => Error::Unsupported { at, what },
        Error::TooLarge { limit, .. } => Error::TooLarge { at, limit },
        other => other,
    }
}
