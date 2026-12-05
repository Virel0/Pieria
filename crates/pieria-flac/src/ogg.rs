//! FLAC in Ogg (RFC 9639, 10.1): the first packet of a logical stream is 0x7F, `FLAC`, a
//! mapping version, the number of header packets to follow (0 if unknown), then the native
//! `fLaC` marker and STREAMINFO; after the other metadata blocks, a packet each, every packet is
//! one frame. A metadata block's first byte can't be 0xFF (type 127 is forbidden), and a frame's
//! is, so the headers end at the first packet that starts with 0xFF. Frames don't depend on each
//! other, so on several threads (`docs/decisions/threads.md`) workers decode them while a reading
//! thread reads ahead, and the calling thread hands them out in order.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, Threads, pipeline};
use pieria_headers::flac::{StreamInfo, parse_header};
use pieria_ogg::{OggReader, flac_stream_start};

use crate::file::{Decoded, Md5Check, matches_stream};
use crate::frame::{Block, FrameDecoder};
use crate::md5::{BlockMd5, Md5};

/// A frame decoded on a worker: its rate, depth, channels, length and samples, or its error,
/// with where its page starts.
type Held = (u64, Result<(u32, u8, u8, usize, Vec<i32>), Error>);

/// The function blocks go to.
type Each<'a> = dyn FnMut(&Block) -> Result<ControlFlow<()>, Error> + 'a;

/// What decoding has handed out so far.
struct Tally {
    md5: Option<Md5>,
    samples: u64,
    /// Whether the stream's last packet was decoded.
    ended: bool,
}

/// Decodes the first FLAC stream of the Ogg file in `source`, calling `each` with every frame's
/// block of audio in order until the stream ends or `each` says to stop, within `limits`, on
/// `threads` threads, and with `verify_md5` checks the audio against STREAMINFO's MD5. A frame
/// that doesn't decode, or whose channels, bit depth or rate differ from STREAMINFO's, is an
/// error, as in a native file; pages that aren't sound are skipped by the Ogg reader and counted
/// in `skipped`. Other streams, and FLAC streams chained after the first, are passed over.
pub fn each_ogg_block<S: Source + Sync + ?Sized>(
    source: &S,
    limits: &Limits,
    verify_md5: bool,
    threads: Threads,
    mut each: impl FnMut(&Block) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let mut reader = OggReader::new(source, *limits);
    let (serial, info) = loop {
        let Some(p) = reader.next_packet()? else {
            return Err(Error::Invalid {
                at: 0,
                what: "an Ogg file without a FLAC stream",
            });
        };
        if let Some(start) = flac_stream_start(p.data).filter(|_| p.first) {
            break (p.serial, parse_header(start)?);
        }
    };
    let mut tally = Tally {
        md5: verify_md5.then(Md5::new),
        samples: 0,
        ended: false,
    };
    let stopped = if threads.get() > 1 {
        on_threads(
            &mut reader,
            serial,
            &info,
            limits,
            threads,
            &mut tally,
            &mut each,
        )?
    } else {
        None
    };
    let stopped = match stopped {
        Some(stopped) => stopped,
        None => on_one(&mut reader, serial, &info, limits, &mut tally, &mut each)?,
    };
    let complete = !stopped && (tally.ended || info.total_samples == Some(tally.samples));
    let md5 = match tally.md5.map(Md5::finish) {
        // Stopped early, as a native file's decode says.
        _ if stopped => Md5Check::NotChecked,
        _ if info.md5 == [0; 16] => Md5Check::NotStored,
        Some(digest) if complete && digest == info.md5 => Md5Check::Matches,
        Some(_) if complete => Md5Check::Differs,
        _ => Md5Check::NotChecked,
    };
    Ok(Decoded {
        samples: tally.samples,
        skipped: reader.skipped(),
        md5,
    })
}

/// Whether `data`, a packet of the stream after its first, is a frame, the headers having
/// ended at the first one.
fn is_frame(audio: &mut bool, data: &[u8]) -> bool {
    *audio = *audio || data.first() == Some(&0xFF);
    *audio
}

/// Decodes the stream's frames on the calling thread; says whether `each` stopped.
fn on_one<S: Source + ?Sized>(
    reader: &mut OggReader<'_, S>,
    serial: u32,
    info: &StreamInfo,
    limits: &Limits,
    tally: &mut Tally,
    each: &mut Each<'_>,
) -> Result<bool, Error> {
    let mut decoder = FrameDecoder::new(Some(*info), *limits);
    let mut audio = false;
    while let Some(p) = reader.next_packet()? {
        if p.serial != serial || !is_frame(&mut audio, p.data) {
            continue;
        }
        let (block, _) = decoder.decode(p.data).map_err(|e| place(e, p.page_at))?;
        matches_stream(&block, info).map_err(|e| place(e, p.page_at))?;
        if hand_out(&block, tally, each)? {
            return Ok(true);
        }
        if p.last {
            tally.ended = true;
            break;
        }
    }
    Ok(false)
}

/// [`on_one`] with the frames decoded on worker threads. `None` if the threads couldn't start,
/// before anything was read, so the calling thread decodes the stream instead.
fn on_threads<S: Source + Sync + ?Sized>(
    reader: &mut OggReader<'_, S>,
    serial: u32,
    info: &StreamInfo,
    limits: &Limits,
    threads: Threads,
    tally: &mut Tally,
    each: &mut Each<'_>,
) -> Result<Option<bool>, Error> {
    let mut started = false;
    let read = |feed: &mut pipeline::Feed<'_, (Vec<u8>, u64, bool)>| -> Result<(), Error> {
        let mut audio = false;
        while let Some(p) = reader.next_packet()? {
            if p.serial != serial || !is_frame(&mut audio, p.data) {
                continue;
            }
            if !feed.send((p.data.to_vec(), p.page_at, p.last)) || p.last {
                return Ok(());
            }
        }
        Ok(())
    };
    let work = |decoder: &mut FrameDecoder, (frame, page, last): (Vec<u8>, u64, bool)| {
        let decoded = decoder.decode(&frame).and_then(|(block, _)| {
            matches_stream(&block, info)?;
            let (rate, bits, channels, len) = (
                block.sample_rate,
                block.bits_per_sample,
                block.channels,
                block.len,
            );
            Ok((rate, bits, channels, len, block.samples.to_vec()))
        });
        ((page, decoded), last)
    };
    let take = |results: &mut pipeline::Results<(Held, bool)>| -> Result<bool, Error> {
        started = true;
        for result in results {
            let ((page, decoded), last) = result?;
            let (sample_rate, bits_per_sample, channels, len, samples) =
                decoded.map_err(|e| place(e, page))?;
            let block = Block {
                sample_rate,
                bits_per_sample,
                channels,
                len,
                samples: &samples,
            };
            if hand_out(&block, tally, each)? {
                return Ok(true);
            }
            if last {
                tally.ended = true;
                return Ok(false);
            }
        }
        Ok(false)
    };
    let worker = || FrameDecoder::new(Some(*info), *limits);
    match pipeline::ordered(threads, read, worker, work, take) {
        Ok(stopped) => stopped.map(Some),
        Err(Error::Thread) if !started => Ok(None),
        Err(e) => Err(e),
    }
}

/// Hands `block` to `each`, checksummed and counted; says whether `each` stopped.
fn hand_out(block: &Block, tally: &mut Tally, each: &mut Each<'_>) -> Result<bool, Error> {
    if let Some(md5) = tally.md5.as_mut() {
        block.update_md5(md5);
    }
    tally.samples += block.len as u64;
    Ok(each(block)?.is_break())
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
