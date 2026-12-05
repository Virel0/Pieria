//! Vorbis in Ogg (Vorbis I, appendix A): a logical stream's first three packets are the
//! headers, the rest audio. A page's granule position is the number of samples decoded up to the
//! end of its last packet, so the first audio page's says how many samples at the start aren't
//! part of the stream, and the last page's how many at the end aren't.

use std::ops::ControlFlow;

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Source};
use pieria_ogg::{OggCodec, OggReader, identify};

use crate::Decoder;

/// How many packets are decoded at once, up to the end of a page: about three seconds of
/// stereo at 44.1 kHz in long blocks, enough for several threads to share.
const BATCH: usize = 128;

/// What [`each_block`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Decoded {
    /// Samples per channel handed out.
    pub samples: u64,
    /// Chained Vorbis streams decoded, one after another.
    pub links: u32,
    /// Audio packets refused as damaged and skipped.
    pub refused: u64,
    /// Bytes of the file skipped because they weren't Ogg pages, and packets lost with them.
    pub skipped: u64,
}

/// The Vorbis stream being decoded.
struct Link {
    serial: u32,
    headers: Vec<Vec<u8>>,
    decoder: Option<Decoder>,
    /// Audio packets waiting, one after another in `bytes`, with their ends and granules.
    bytes: Vec<u8>,
    packets: Vec<(usize, Option<u64>)>,
    /// Samples decoded so far, before trimming.
    decoded: u64,
    /// Samples at the start to drop, once the first audio page's granule position is known.
    skip: Option<u64>,
}

/// Decodes the first Vorbis stream of the Ogg file in `source`, and those chained after it, a
/// batch of packets at a time, calling `each` with every block of audio in order until the file
/// ends or `each` says to stop, within `limits`. Samples before the first audio page's granule
/// position and after the last page's are dropped (Vorbis I, A.2). Streams of other codecs, and
/// Vorbis streams beside the one decoded, are passed over. Each batch is decoded on `threads`
/// threads, or as many as [`Decoder::set_threads`]'s default.
pub fn each_block<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    threads: Option<usize>,
    mut each: impl FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let mut reader = OggReader::new(source, *limits);
    let mut done = Decoded::default();
    let mut link: Option<Link> = None;
    while let Some(p) = reader.next_packet()? {
        if p.first && identify(p.data) == OggCodec::Vorbis {
            // A stream's first page in the middle of another's audio starts a chained link: the
            // stream before lost its last page. One beside another's headers is grouped with it,
            // and passed over.
            match link.as_mut() {
                Some(l) if l.decoded > 0 || !l.packets.is_empty() => {
                    if l.flush(true, &mut done, &mut each)? {
                        return Ok(finish(done, &reader));
                    }
                }
                Some(_) => continue,
                None => {}
            }
            link = Some(Link {
                serial: p.serial,
                headers: Vec::new(),
                decoder: None,
                bytes: Vec::new(),
                packets: Vec::new(),
                decoded: 0,
                skip: None,
            });
            done.links += 1;
        }
        let Some(l) = link.as_mut().filter(|l| l.serial == p.serial) else {
            continue;
        };
        if l.decoder.is_none() {
            l.headers.push(p.data.to_vec());
            if let [id, comment, setup] = l.headers.as_slice() {
                let mut decoder = Decoder::new(id, comment, setup, limits)?;
                if let Some(threads) = threads {
                    decoder.set_threads(threads);
                }
                l.decoder = Some(decoder);
            }
            continue;
        }
        limits.allocation((l.bytes.len() + p.data.len()) as u64, p.page_at)?;
        l.bytes.extend_from_slice(p.data);
        l.packets.push((l.bytes.len(), p.granule));
        let full = l.packets.len() >= BATCH && p.granule.is_some();
        if full || p.last {
            let stop = l.flush(p.last, &mut done, &mut each)?;
            if p.last {
                link = None;
            }
            if stop {
                return Ok(finish(done, &reader));
            }
        }
    }
    if let Some(l) = link.as_mut() {
        l.flush(true, &mut done, &mut each)?;
    }
    Ok(finish(done, &reader))
}

fn finish<S: Source + ?Sized>(mut done: Decoded, reader: &OggReader<'_, S>) -> Decoded {
    done.skipped = reader.skipped() + reader.dropped();
    done
}

impl Link {
    /// Decodes the packets waiting, the stream's last if `last`, trims them by the granule
    /// positions and hands them to `each`; says whether `each` asked to stop.
    fn flush(
        &mut self,
        last: bool,
        done: &mut Decoded,
        each: &mut impl FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error>,
    ) -> Result<bool, Error> {
        let Some(decoder) = self.decoder.as_mut() else {
            return Ok(false);
        };
        let mut packets = Vec::with_capacity(self.packets.len());
        let mut from = 0;
        for &(end, _) in &self.packets {
            packets.push(self.bytes.get(from..end).unwrap_or_default());
            from = end;
        }
        let total = decoder.decode_batch(&packets)?.len as u64;
        // Where the batch starts and ends in samples decoded, and where the stream's own
        // samples do by the granule positions.
        let start = self.decoded;
        let mut at = start;
        let mut end = u64::MAX;
        let final_granule = self.packets.iter().rposition(|p| p.1.is_some());
        for (i, ((_, granule), result)) in
            self.packets.iter().zip(decoder.batch_results()).enumerate()
        {
            match result {
                Ok(len) => at += *len as u64,
                Err(_) => done.refused += 1,
            }
            let Some(g) = *granule else {
                continue;
            };
            // A first audio page that is also the last says where the stream ends, not where it
            // starts: its shortfall is padding at the end, as libvorbis takes it.
            let only = last && final_granule == Some(i);
            let skip = *self
                .skip
                .get_or_insert(if only { 0 } else { at.saturating_sub(g) });
            if last {
                end = g.saturating_add(skip);
            }
        }
        self.decoded = start + total;
        self.bytes.clear();
        self.packets.clear();
        let skip = self.skip.unwrap_or(0);
        let keep_from = skip.max(start) - start;
        let keep_to = end.clamp(start, start + total) - start;
        let block = decoder.trim(
            keep_from as usize,
            keep_to.saturating_sub(keep_from) as usize,
        );
        if block.len == 0 {
            return Ok(false);
        }
        done.samples += block.len as u64;
        Ok(each(&block)?.is_break())
    }
}
