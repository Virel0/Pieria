//! Opus in Ogg (RFC 7845): a logical stream's first packet is its `OpusHead`, its second its
//! tags, the rest audio, trimmed as ffmpeg trims them (`docs/observations/opus-in-containers.md`):
//! the header's pre-skip is dropped from the start, and the stream's last page is cut to end at
//! its granule position, counted from the page before's. The other pages' granule positions,
//! the first audio page's included, change nothing.
//!
//! On several threads, packets are read on a thread of their own and a multistream track's
//! streams decoded side by side, through [`StreamDecoder::decode_threaded`].
//!
//! [`Writer`] writes a stream: its headers ([`opus_head`], [`opus_tags`]) and packets in pages,
//! trimmed at the end to the samples given.

use std::ops::ControlFlow;
use std::sync::mpsc;

use pieria_core::{Error, Limits, Source, Threads};
use pieria_headers::opus::{OpusConfig, parse_opus_head};
use pieria_ogg::{OggCodec, OggReader, Packet, identify};

use crate::StreamDecoder;
use crate::decoder::FloatBlock;
use trim::Trim;

mod trim;
mod write;

pub use write::{Writer, opus_head, opus_tags};

/// What [`each_block`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Decoded {
    /// Samples per channel handed out.
    pub samples: u64,
    /// Chained Opus streams decoded, one after another.
    pub links: u32,
    /// Audio packets refused as damaged and skipped.
    pub refused: u64,
    /// Bytes of the file skipped because they weren't Ogg pages, and packets lost with them.
    pub skipped: u64,
}

/// A stream that starts: its serial number and `OpusHead` packet.
type Start = (u32, Vec<u8>);

/// Decodes the first Opus stream of the Ogg file in `source`, and those chained after it,
/// calling `each` with every block of audio in order, and the header of its link, until the file
/// ends or `each` says to stop, within `limits`, on `threads` threads. Streams of other codecs,
/// and Opus streams beside the one decoded, are passed over. A header that doesn't parse is an
/// error, and one whose channel mapping family isn't 0, 1 or 255 is unsupported.
pub fn each_block<S: Source + Sync + ?Sized>(
    source: &S,
    limits: &Limits,
    threads: Threads,
    mut each: impl FnMut(&FloatBlock<'_>, &OpusConfig) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let mut reader = OggReader::new(source, *limits);
    let mut done = Decoded::default();
    let mut next = first_opus(&mut reader)?;
    while let Some((serial, head)) = next.take() {
        let config = parse_opus_head(&head)?;
        if !tags(&mut reader, serial)? {
            break;
        }
        // The pre-skip is dropped here, with the trim at the end, rather than by the decoder.
        let mut decoder = StreamDecoder::new(&OpusConfig {
            pre_skip: 0,
            ..config.clone()
        })?;
        done.links += 1;
        let mut trim = Trim::new(decoder.channels(), u64::from(config.pre_skip), *limits);
        let mut each = |block: &FloatBlock<'_>| each(block, &config);
        let mut link = Link {
            reader: &mut reader,
            serial,
            next: &mut next,
        };
        if link.decode(&mut decoder, threads, &mut trim, &mut done, &mut each)? {
            break;
        }
        // A link that ended with its last page leaves the next to be found.
        if next.is_none() {
            next = first_opus(&mut reader)?;
        }
    }
    done.skipped = reader.skipped() + reader.dropped();
    Ok(done)
}

/// The next Opus stream to start.
fn first_opus<S: Source + ?Sized>(reader: &mut OggReader<'_, S>) -> Result<Option<Start>, Error> {
    while let Some(p) = reader.next_packet()? {
        if let Some(start) = opus_start(&p) {
            return Ok(Some(start));
        }
    }
    Ok(None)
}

/// The serial number and first packet of `p`'s stream, if `p` starts an Opus stream.
fn opus_start(p: &Packet<'_>) -> Option<Start> {
    (p.first && identify(p.data) == OggCodec::Opus).then(|| (p.serial, p.data.to_vec()))
}

/// Reads past stream `serial`'s tags, its second packet; false if the file ends first.
fn tags<S: Source + ?Sized>(reader: &mut OggReader<'_, S>, serial: u32) -> Result<bool, Error> {
    while let Some(p) = reader.next_packet()? {
        if p.serial == serial {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A link being decoded: the reader, its stream's serial number, and where the start of a
/// chained stream after it goes.
struct Link<'r, 'a, S: Source + ?Sized> {
    reader: &'r mut OggReader<'a, S>,
    serial: u32,
    next: &'r mut Option<Start>,
}

impl<S: Source + Sync + ?Sized> Link<'_, '_, S> {
    /// Decodes the link's audio packets up to its last, the file's end, or the start of a
    /// chained stream; says whether `each` stopped.
    fn decode(
        &mut self,
        decoder: &mut StreamDecoder,
        threads: Threads,
        trim: &mut Trim,
        done: &mut Decoded,
        each: &mut dyn FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error>,
    ) -> Result<bool, Error> {
        let Self {
            reader,
            serial,
            next,
        } = self;
        let serial = *serial;
        // Each packet's page granule position and whether it's the stream's last, sent ahead of
        // the packet, so they reach the blocks in the same order.
        let (marks, marked) = mpsc::channel::<(Option<u64>, bool)>();
        let read = move |put: &mut dyn FnMut(Vec<u8>) -> bool| -> Result<(), Error> {
            while let Some(p) = reader.next_packet()? {
                if let Some(start) = opus_start(&p) {
                    **next = Some(start);
                    break;
                }
                if p.serial != serial {
                    continue;
                }
                let last = p.last;
                if marks.send((p.granule, last)).is_err() || !put(p.data.to_vec()) || last {
                    break;
                }
            }
            Ok(())
        };
        let mut ended = Ok(false);
        decoder.decode_threaded(threads, read, |block| {
            let Ok((granule, last)) = marked.try_recv() else {
                ended = Err(Error::Thread);
                return ControlFlow::Break(());
            };
            let pushed = match block {
                Ok(block) => trim.push(&block, granule, last, done, each),
                Err(_) => {
                    done.refused += 1;
                    trim.page_end(granule, last, done, each)
                }
            };
            match pushed {
                Ok(false) => ControlFlow::Continue(()),
                stopped => {
                    ended = stopped;
                    ControlFlow::Break(())
                }
            }
        })?;
        if ended? {
            return Ok(true);
        }
        trim.finish(done, each)
    }
}

#[cfg(test)]
mod tests;
