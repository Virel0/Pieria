//! Vorbis in Ogg (Vorbis I, appendix A): a logical stream's first three packets are the
//! headers, the rest audio. A page's granule position is the number of samples decoded up to the
//! end of its last packet, so the first audio page's says how many samples at the start aren't
//! part of the stream, and the last page's how many at the end aren't.
//!
//! On several threads (`docs/decisions/threads.md`), a reading thread hands each audio packet to
//! worker threads, which decode it up to its windowed block, and the calling thread overlaps the
//! blocks in order: a block depends only on its packet.

use std::ops::ControlFlow;

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Source, Threads, pipeline};
use pieria_ogg::{OggCodec, OggReader, Packet, identify};

use crate::Decoder;
use crate::decoder::Worker;
use trim::Trim;

mod trim;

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

/// An audio packet as the reading thread hands it on: its bytes, its page's granule position
/// if it's the last to end there, and whether it's the stream's last.
struct Job {
    data: Vec<u8>,
    granule: Option<u64>,
    last: bool,
}

/// How many packets a worker takes at once: handing them over one at a time would cost more
/// than a short packet's decode.
const PER_JOB: usize = 16;

/// A worker's result: the job's granule position and last flag, and its windowed block and
/// size or why the packet was refused.
type Windowed = (Option<u64>, bool, Result<(usize, Vec<f32>), Error>);

/// The function blocks go to.
type Each<'a> = dyn FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error> + 'a;

/// Decodes the first Vorbis stream of the Ogg file in `source`, and those chained after it,
/// calling `each` with every block of audio in order until the file ends or `each` says to stop,
/// within `limits`, on `threads` threads. Samples before the first audio page's granule
/// position and after the last page's are dropped (Vorbis I, A.2). Streams of other codecs, and
/// Vorbis streams beside the one decoded, are passed over.
pub fn each_block<S: Source + Sync + ?Sized>(
    source: &S,
    limits: &Limits,
    threads: Threads,
    mut each: impl FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let mut reader = OggReader::new(source, *limits);
    let mut done = Decoded::default();
    let mut next = first_vorbis(&mut reader)?;
    while let Some((serial, id)) = next.take() {
        let Some(mut decoder) = headers(&mut reader, serial, id, limits)? else {
            break;
        };
        done.links += 1;
        let mut trim = Trim::new(decoder.codec.channels);
        let stopped = if threads.get() > 1 {
            link_on_threads(
                &mut reader,
                serial,
                &mut decoder,
                threads,
                &mut trim,
                &mut next,
                &mut done,
                &mut each,
            )?
        } else {
            None
        };
        let stopped = match stopped {
            Some(stopped) => stopped,
            None => link(
                &mut reader,
                serial,
                &mut decoder,
                &mut trim,
                &mut next,
                &mut done,
                &mut each,
            )?,
        };
        if stopped {
            break;
        }
        // A link that ended with its last page leaves the next to be found.
        if next.is_none() {
            next = first_vorbis(&mut reader)?;
        }
    }
    done.skipped = reader.skipped() + reader.dropped();
    Ok(done)
}

/// The serial number and identification header of the next Vorbis stream to start.
fn first_vorbis<S: Source + ?Sized>(
    reader: &mut OggReader<'_, S>,
) -> Result<Option<(u32, Vec<u8>)>, Error> {
    while let Some(p) = reader.next_packet()? {
        if let Some(start) = vorbis_start(&p) {
            return Ok(Some(start));
        }
    }
    Ok(None)
}

/// The serial number and first packet of `p`'s stream, if `p` starts a Vorbis stream.
fn vorbis_start(p: &Packet<'_>) -> Option<(u32, Vec<u8>)> {
    (p.first && identify(p.data) == OggCodec::Vorbis).then(|| (p.serial, p.data.to_vec()))
}

/// A decoder of stream `serial`, from its identification header `id` and the two header
/// packets after it; `None` if the file ends first.
fn headers<S: Source + ?Sized>(
    reader: &mut OggReader<'_, S>,
    serial: u32,
    id: Vec<u8>,
    limits: &Limits,
) -> Result<Option<Decoder>, Error> {
    let mut packets = vec![id];
    while packets.len() < 3 {
        let Some(p) = reader.next_packet()? else {
            return Ok(None);
        };
        if p.serial == serial {
            packets.push(p.data.to_vec());
        }
    }
    let [id, comment, setup] = packets.as_slice() else {
        return Ok(None);
    };
    Decoder::new(id, comment, setup, limits).map(Some)
}

/// Decodes stream `serial`'s audio packets on the calling thread up to its last, the file's
/// end, or the start of a chained stream, which is left in `next`; says whether `each` stopped.
#[allow(
    clippy::too_many_arguments,
    reason = "a link's state, passed down from one place"
)]
fn link<S: Source + ?Sized>(
    reader: &mut OggReader<'_, S>,
    serial: u32,
    decoder: &mut Decoder,
    trim: &mut Trim,
    next: &mut Option<(u32, Vec<u8>)>,
    done: &mut Decoded,
    each: &mut Each<'_>,
) -> Result<bool, Error> {
    while let Some(p) = reader.next_packet()? {
        if let Some(start) = vorbis_start(&p) {
            *next = Some(start);
            break;
        }
        if p.serial != serial {
            continue;
        }
        let (granule, last) = (p.granule, p.last);
        match decoder.decode(p.data) {
            Ok(block) => {
                if trim.push(&block, granule, last, done, each)? {
                    return Ok(true);
                }
            }
            Err(_) => {
                done.refused += 1;
                if trim.page_end(granule, last, done, each)? {
                    return Ok(true);
                }
            }
        }
        if last {
            return Ok(false);
        }
    }
    trim.finish(done, each)
}

/// [`link`] with the packets decoded on worker threads. `None` if the threads couldn't start,
/// before anything was read, so the calling thread decodes the link instead.
#[allow(
    clippy::too_many_arguments,
    reason = "a link's state, passed down from one place"
)]
fn link_on_threads<S: Source + Sync + ?Sized>(
    reader: &mut OggReader<'_, S>,
    serial: u32,
    decoder: &mut Decoder,
    threads: Threads,
    trim: &mut Trim,
    next: &mut Option<(u32, Vec<u8>)>,
    done: &mut Decoded,
    each: &mut Each<'_>,
) -> Result<Option<bool>, Error> {
    let Decoder { codec, state } = decoder;
    let codec = &*codec;
    let mut started = false;
    let read = |feed: &mut pipeline::Feed<'_, Vec<Job>>| -> Result<(), Error> {
        let mut jobs = Vec::with_capacity(PER_JOB);
        while let Some(p) = reader.next_packet()? {
            if let Some(start) = vorbis_start(&p) {
                *next = Some(start);
                break;
            }
            if p.serial != serial {
                continue;
            }
            jobs.push(Job {
                data: p.data.to_vec(),
                granule: p.granule,
                last: p.last,
            });
            if p.last {
                break;
            }
            if jobs.len() == PER_JOB && !feed.send(std::mem::take(&mut jobs)) {
                return Ok(());
            }
        }
        if !jobs.is_empty() {
            feed.send(jobs);
        }
        Ok(())
    };
    let work = |worker: &mut Worker, jobs: Vec<Job>| -> Vec<Windowed> {
        jobs.into_iter()
            .map(|job| {
                let mut block = Vec::new();
                let n = worker.windowed(codec, &job.data, &mut block);
                (job.granule, job.last, n.map(|n| (n, block)))
            })
            .collect()
    };
    let take = |results: &mut pipeline::Results<Vec<Windowed>>| -> Result<bool, Error> {
        started = true;
        for result in results.flat_map(|r| match r {
            Ok(done) => done.into_iter().map(Ok).collect::<Vec<_>>(),
            Err(e) => vec![Err(e)],
        }) {
            let (granule, last, decoded) = result?;
            match decoded {
                Ok((n, block)) => {
                    state.overlap(codec, n, &block);
                    if trim.push(&state.block(codec), granule, last, done, each)? {
                        return Ok(true);
                    }
                }
                Err(_) => {
                    done.refused += 1;
                    if trim.page_end(granule, last, done, each)? {
                        return Ok(true);
                    }
                }
            }
            if last {
                return Ok(false);
            }
        }
        trim.finish(done, each)
    };
    let result = pipeline::ordered(threads, read, || Worker::new(codec), work, take);
    match result {
        Ok(stopped) => stopped.map(Some),
        Err(Error::Thread) if !started => Ok(None),
        Err(e) => Err(e),
    }
}
