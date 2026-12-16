//! Decoding on a thread of its own while the caller works on what was decoded, as ffmpeg runs
//! its decoder and its filters apart (`docs/decisions/threads.md`).

use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;

use pieria_core::audio::{Block, FloatBlock};
use pieria_core::pipeline::{self, Batch};
use pieria_core::{Error, Limits, Source, Threads};
use pieria_pcm::Audio;
use pieria_probe::Codec;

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
    let damaged = AtomicU64::new(0);
    let counted = || Seek::default().counting(&damaged);
    if chosen.reads_on_own_thread(&codec) {
        let samples = chosen.decode(source, &codec, limits, threads, &counted(), &mut each)?;
        return Ok(Decoded {
            codec,
            samples,
            damaged: damaged.into_inner(),
        });
    }
    let spare = Spare::default();
    let batch = Batch {
        items: BATCH_BLOCKS,
        bytes: BATCH_BYTES,
        weigh: Owned::bytes,
    };
    let mut samples = 0u64;
    let taken = pipeline::read_ahead(
        batch,
        |feed| {
            let mut send = |audio: &Audio<'_>, speakers: &[u32]| {
                let owned = Owned::of(audio, speakers, &spare);
                Ok(if feed.send(owned) {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                })
            };
            chosen
                .decode(source, &codec, limits, threads, &counted(), &mut send)
                .map(|_| ())
        },
        |blocks| -> Result<(), Error> {
            for owned in blocks {
                let owned = owned?;
                let flow = each(&owned.audio(), &owned.speakers)?;
                samples += owned.len as u64;
                spare.give(owned);
                if flow.is_break() {
                    break;
                }
            }
            Ok(())
        },
    );
    match taken {
        Ok(result) => result?,
        // The thread couldn't start, so nothing was decoded yet.
        Err(_) => {
            let samples =
                chosen.decode(source, &codec, limits, Threads::ONE, &counted(), &mut each)?;
            return Ok(Decoded {
                codec,
                samples,
                damaged: damaged.into_inner(),
            });
        }
    }
    Ok(Decoded {
        codec,
        samples,
        damaged: damaged.into_inner(),
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A decoded block, copied, and its channels' speakers.
struct Owned {
    ints: Vec<i32>,
    floats: Vec<f32>,
    /// The block's description, its samples aside: integer if `bits_per_sample` is given.
    sample_rate: u32,
    bits_per_sample: Option<u8>,
    channels: u8,
    len: usize,
    speakers: Vec<u32>,
}

impl Owned {
    fn of(audio: &Audio<'_>, speakers: &[u32], spare: &Spare) -> Self {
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
