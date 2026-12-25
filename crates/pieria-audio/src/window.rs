//! Decoding from near a time: [`each_block_from`] starts a stream's decode a little before a
//! time on the file's timeline, where the container's index says where to start reading
//! (Matroska's cues, MP4's sample tables), and says where on the stream's timeline each block
//! sits, so a caller can cut a window out of it as ffmpeg's `-ss` and `-t` cut one.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::atomic::AtomicU64;

use pieria_core::{Error, Limits, Source, Threads};
use pieria_pcm::Audio;
use pieria_probe::Codec;

use crate::sink::{Sink, Timed};
use crate::{Decoded, decode};

/// How long before the time asked for a seek starts reading, so the decoder has settled (a
/// transform's overlap, MP3's bit reservoir, Opus's pre-roll) before the first sample wanted.
pub(crate) const PREROLL_NS: u64 = 1_000_000_000;

/// Where a decode starts, and where it tells the position of each block it hands out.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Seek<'a> {
    /// A time on the file's timeline, in nanoseconds, to start at or before; `None` starts
    /// at the stream's start.
    pub(crate) from_ns: Option<u64>,
    told: Option<&'a Cell<i64>>,
    /// Where the time a transport stream states for each block is told.
    stated: Option<&'a Cell<Option<u64>>>,
    /// Where the place each block's own time gives it is told.
    timed: Option<&'a Cell<Option<Timed>>>,
    /// Where frames handed out with part of their audio damaged are counted.
    damaged: Option<&'a AtomicU64>,
}

impl<'a> Seek<'a> {
    /// Has `sink` tell where its blocks sit, if this seek asks.
    pub(crate) fn tell<'s>(&self, sink: &mut Sink<'s, '_>)
    where
        'a: 's,
    {
        if let Some(told) = self.told {
            sink.tell(told);
        }
        if let Some(stated) = self.stated {
            sink.tell_stated(stated);
        }
        if let Some(timed) = self.timed {
            sink.tell_timed(timed);
        }
        if let Some(damaged) = self.damaged {
            sink.count_damage(damaged);
        }
    }

    /// Whether blocks' own times are asked for.
    pub(crate) fn times(&self) -> bool {
        self.timed.is_some()
    }

    /// This seek, counting frames handed out with part of their audio damaged in `damaged`.
    pub(crate) fn counting<'b>(self, damaged: &'b AtomicU64) -> Seek<'b>
    where
        'a: 'b,
    {
        Seek {
            damaged: Some(damaged),
            ..self
        }
    }

    /// The time to start reading at, in nanoseconds on the file's timeline: a little before
    /// the time asked for. `None` reads from the start.
    pub(crate) fn read_from_ns(&self) -> Option<u64> {
        self.from_ns
            .map(|ns| ns.saturating_sub(PREROLL_NS))
            .filter(|&ns| ns > 0)
    }
}

/// Decodes audio stream `stream` of the file in `source` (as [`each_block`](crate::each_block)
/// picks it) from at or a little before `from_ns` nanoseconds on the file's timeline (the
/// timeline `pieria_probe`'s report gives `start_ns` on), calling `each` with every block, the
/// speakers of its channels and where its first sample sits: samples at the block's rate from
/// the timeline's 0, so that sample `n` plays at `n / rate` seconds. A Matroska file with cues
/// and an MP4 file's sample tables are read from where the index puts the time, less a second
/// so the decoder settles, and AC-3 and DTS in a program stream from where its clock does; other
/// files are decoded from their start. In Matroska, whose times
/// are coarser than a sample, a block's place is the nearest whole frame for codecs whose
/// frames all last the same. One thread decodes. `found` is called with the codec before the
/// first block.
pub fn each_block_from<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    from_ns: u64,
    mut found: impl FnMut(&Codec),
    mut each: impl FnMut(&Audio<'_>, &[u32], i64) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let told = Cell::new(0);
    let seek = Seek {
        from_ns: Some(from_ns),
        told: Some(&told),
        ..Seek::default()
    };
    let mut each = |audio: &Audio<'_>, speakers: &[u32]| each(audio, speakers, told.get());
    decode(
        source,
        stream,
        limits,
        Threads::ONE,
        &seek,
        &mut found,
        &mut each,
    )
}

/// Decodes as [`each_block`](crate::each_block) does, telling `each` with every block the time its
/// container states for it, where that is a transport stream: the presentation time of the PES
/// packet whose first frame the block is, in ticks of the stream's 90 kHz clock, which wraps at 33
/// bits. The packet's other frames have none, and neither do other containers' blocks. Where packets
/// were lost, or the stream was cut, the times say so and the count of samples doesn't.
pub fn each_block_stated<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    mut each: impl FnMut(&Audio<'_>, &[u32], Option<u64>) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let stated = Cell::new(None);
    let seek = Seek {
        stated: Some(&stated),
        ..Seek::default()
    };
    let mut each = |audio: &Audio<'_>, speakers: &[u32]| each(audio, speakers, stated.get());
    decode(
        source,
        stream,
        limits,
        Threads::ONE,
        &seek,
        &mut |_| {},
        &mut each,
    )
}

/// Decodes as [`each_block`](crate::each_block) does, or with `from_ns` from a little before that
/// time as [`each_block_from`] does, telling `each` with every block where its container's own time
/// for it puts it ([`Timed`]): in a Matroska block, an MP4 sample or a transport stream's PES
/// packet with a time, that of the first block decoded from it. Its other blocks have none, and
/// neither do other files' or PCM's in MP4. Where frames were lost or left out, the times say so and
/// the count of samples doesn't.
pub fn each_block_timed<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    from_ns: Option<u64>,
    mut each: impl FnMut(&Audio<'_>, &[u32], Option<Timed>) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let timed = Cell::new(None);
    let seek = Seek {
        from_ns,
        timed: Some(&timed),
        ..Seek::default()
    };
    let mut each = |audio: &Audio<'_>, speakers: &[u32]| each(audio, speakers, timed.get());
    decode(
        source,
        stream,
        limits,
        Threads::ONE,
        &seek,
        &mut |_| {},
        &mut each,
    )
}
