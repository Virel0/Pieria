//! Decoding on a thread of its own while the caller works on what was decoded, as ffmpeg runs
//! its decoder and its filters apart (`docs/decisions/threads.md`).

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::Mutex;

use pieria_core::audio::{Block, FloatBlock};
use pieria_core::pipeline::{self, Batch};
use pieria_core::{Error, Limits, Source, Threads};
use pieria_pcm::Audio;
use pieria_probe::Codec;

use crate::sink::Harm;
use crate::window::Seek;
use crate::{Decoded, choose, decode};

/// How many blocks, and how many bytes of samples, the decoding thread hands over at a time: a
/// fraction of a second of audio, so neither thread waits on the other for each block.
const BATCH_BLOCKS: usize = 64;
const BATCH_BYTES: usize = 1 << 20;

/// The most spare sample buffers kept for the decoding thread to copy blocks into.
const SPARE: usize = 64;

/// Decodes as [`each_block`](crate::each_block) does, calling `each` with the same blocks in the
/// same order and giving the same result, with the decoding on a thread of its own while `each`
/// runs on the calling thread, so the two overlap. With one thread, or if the thread can't be
/// started, it is `each_block`.
pub fn each_block_threaded<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    threads: Threads,
    each: impl FnMut(&Audio<'_>, &[u32]) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    each_block_with_codec(source, stream, limits, threads, |_| {}, each)
}

/// Decodes as [`each_block_from`](crate::each_block_from) does, calling `each` with the same
/// blocks, speakers and positions in the same order and giving the same result, with the
/// decoding on a thread of its own while `each` runs on the calling thread, or, for a decoder that
/// reads and decodes on threads of its own ([`each_block_with_codec`]), on [`Threads::default`]'s.
/// If the thread can't be started, it is `each_block_from`.
pub fn each_block_from_ahead<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    from_ns: u64,
    mut found: impl FnMut(&Codec),
    mut each: impl FnMut(&Audio<'_>, &[u32], i64) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let (chosen, codec) = choose(source, stream, limits)?;
    found(&codec);
    let harm = Harm::default();
    // The decoder tells each block's position just before it hands the block out. One thread
    // decodes but for ALAC: other decoders that share out their frames don't follow the positions.
    let decode = |threads: Threads, each: &mut Placed<'_>| {
        let told = Cell::new(0);
        let seek = Seek::telling(from_ns, &told).counting(&harm);
        let mut each = |audio: &Audio<'_>, speakers: &[u32]| each(audio, speakers, told.get());
        chosen.decode(source, &codec, limits, threads, &seek, &mut each)
    };
    let samples = if chosen.reads_on_own_thread(&codec) {
        decode(Threads::default(), &mut each)?
    } else {
        match hand_over(&harm, |send| decode(Threads::ONE, send), &mut each) {
            Ok(samples) => samples?,
            // The thread couldn't start, so nothing was decoded yet.
            Err(_) => decode(Threads::ONE, &mut each)?,
        }
    };
    Ok(harm.decoded(codec, samples))
}

/// [`each_block_threaded`], calling `found` with the stream's codec before the first block. An
/// Opus stream of mapping family 255 hands out speaker 0 for every channel, as a file that
/// doesn't say which speakers its channels feed does, but its channels have none (RFC 7845,
/// 5.1.1): the codec tells the two apart.
///
/// A decoder that already reads and decodes on threads of its own, ALAC in MP4 and Matroska,
/// hands its blocks to the calling thread directly: a decoding thread between them would only
/// copy each block again and hold a second queue of them.
pub fn each_block_with_codec<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    threads: Threads,
    mut found: impl FnMut(&Codec),
    mut each: impl FnMut(&Audio<'_>, &[u32]) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    if threads.get() == 1 {
        return decode(
            source,
            stream,
            limits,
            Threads::ONE,
            &Seek::default(),
            &mut found,
            &mut each,
        );
    }
    let (chosen, codec) = choose(source, stream, limits)?;
    found(&codec);
    let harm = Harm::default();
    let counted = || Seek::default().counting(&harm);
    if chosen.reads_on_own_thread(&codec) {
        let samples = chosen.decode(source, &codec, limits, threads, &counted(), &mut each)?;
        return Ok(harm.decoded(codec, samples));
    }
    let decode = |threads: Threads, each: &mut Placed<'_>| {
        let mut each = |audio: &Audio<'_>, speakers: &[u32]| each(audio, speakers, 0);
        chosen.decode(source, &codec, limits, threads, &counted(), &mut each)
    };
    let mut each = |audio: &Audio<'_>, speakers: &[u32], _| each(audio, speakers);
    let samples = match hand_over(&harm, |send| decode(threads, send), &mut each) {
        Ok(samples) => samples?,
        // The thread couldn't start, so nothing was decoded yet.
        Err(_) => decode(Threads::ONE, &mut each)?,
    };
    Ok(harm.decoded(codec, samples))
}

/// What takes a block, its channels' speakers and its position, 0 where nobody asks for it.
type Placed<'a> = dyn FnMut(&Audio<'_>, &[u32], i64) -> Result<ControlFlow<()>, Error> + 'a;

/// Runs `decode` on a thread of its own, handing the blocks it sends to `each` on the calling
/// thread, and says how many samples per channel `each` took. The outer error says that the
/// thread couldn't start and neither was called.
/// What the decoder counted in `harm` past the block `each` stopped at is taken back.
fn hand_over(
    harm: &Harm,
    decode: impl FnOnce(&mut Placed<'_>) -> Result<u64, Error> + Send,
    each: &mut Placed<'_>,
) -> Result<Result<u64, Error>, Error> {
    let spare = Spare::default();
    let batch = Batch {
        items: BATCH_BLOCKS,
        bytes: BATCH_BYTES,
        weigh: Owned::bytes,
    };
    let mut stopped = None;
    let result = pipeline::read_ahead(
        batch,
        |feed| {
            decode(&mut |audio, speakers, at| {
                let owned = Owned::of((audio, speakers, at), harm.so_far(), &spare);
                Ok(if feed.send(owned) {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                })
            })
            .map(|_| ())
        },
        |blocks| {
            let mut samples = 0u64;
            for owned in blocks {
                let owned = owned?;
                let flow = each(&owned.audio(), &owned.speakers, owned.at)?;
                samples += owned.len as u64;
                let harm = owned.harm;
                spare.give(owned);
                if flow.is_break() {
                    stopped = Some(harm);
                    break;
                }
            }
            Ok(samples)
        },
    );
    if let Some(counted) = stopped {
        harm.back_to(counted);
    }
    result
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A decoded block, copied, its channels' speakers and its position.
struct Owned {
    ints: Vec<i32>,
    floats: Vec<f32>,
    /// The block's description, its samples aside: integer if `bits_per_sample` is given.
    sample_rate: u32,
    bits_per_sample: Option<u8>,
    channels: u8,
    len: usize,
    speakers: Vec<u32>,
    at: i64,
    /// What was counted of the stream's damage up to this block.
    harm: [u64; 2],
}

impl Owned {
    fn of((audio, speakers, at): (&Audio<'_>, &[u32], i64), harm: [u64; 2], spare: &Spare) -> Self {
        let (mut ints, mut floats) = (Vec::new(), Vec::new());
        let (sample_rate, bits_per_sample, channels, len) = match audio {
            Audio::Int(b) => {
                ints = spare.ints();
                ints.extend_from_slice(b.samples);
                (b.sample_rate, Some(b.bits_per_sample), b.channels, b.len)
            }
            Audio::Float(b) => {
                floats = spare.floats();
                floats.extend_from_slice(b.samples);
                (b.sample_rate, None, b.channels, b.len)
            }
        };
        Self {
            ints,
            floats,
            sample_rate,
            bits_per_sample,
            channels,
            len,
            speakers: speakers.to_vec(),
            at,
            harm,
        }
    }

    fn audio(&self) -> Audio<'_> {
        match self.bits_per_sample {
            Some(bits_per_sample) => Audio::Int(Block {
                sample_rate: self.sample_rate,
                bits_per_sample,
                channels: self.channels,
                len: self.len,
                samples: &self.ints,
            }),
            None => Audio::Float(FloatBlock {
                sample_rate: self.sample_rate,
                channels: self.channels,
                len: self.len,
                samples: &self.floats,
            }),
        }
    }

    fn bytes(&self) -> usize {
        4 * (self.ints.len() + self.floats.len())
    }
}

/// Sample buffers the calling thread is done with, for the decoding thread to reuse.
#[derive(Default)]
struct Spare {
    ints: Mutex<Vec<Vec<i32>>>,
    floats: Mutex<Vec<Vec<f32>>>,
}

impl Spare {
    fn ints(&self) -> Vec<i32> {
        let mut v = lock(&self.ints).pop().unwrap_or_default();
        v.clear();
        v
    }

    fn floats(&self) -> Vec<f32> {
        let mut v = lock(&self.floats).pop().unwrap_or_default();
        v.clear();
        v
    }

    fn give(&self, owned: Owned) {
        keep(&self.ints, owned.ints);
        keep(&self.floats, owned.floats);
    }
}

/// Keeps `buffer` for reuse if it holds anything and there's room.
fn keep<T>(kept: &Mutex<Vec<Vec<T>>>, buffer: Vec<T>) {
    let mut kept = lock(kept);
    if kept.len() < SPARE && buffer.capacity() > 0 {
        kept.push(buffer);
    }
}
