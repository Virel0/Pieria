//! Decoding from near a time: [`each_block_from`] starts a stream's decode a little before a
//! time on the file's timeline, where the container's index says where to start reading
//! (Matroska's cues, MP4's sample tables), and says where on the stream's timeline each block
//! sits, so a caller can cut a window out of it as ffmpeg's `-ss` and `-t` cut one.

use std::cell::Cell;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, Threads};
use pieria_pcm::Audio;
use pieria_probe::Codec;

use crate::sink::{Harm, Sink, Timed};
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
    /// Where the place each block's own time gives it is told.
    timed: Option<&'a Cell<Option<Timed>>>,
    /// Where damage is counted.
    harm: Option<&'a Harm>,
    /// Where the Matroska cluster to start at does in the file, in place of a time.
    pub(crate) cluster: Option<u64>,
}

impl<'a> Seek<'a> {
    /// A seek to `from_ns` that tells `told` the position of each block.
    pub(crate) fn telling(from_ns: u64, told: &'a Cell<i64>) -> Self {
        Self {
            from_ns: Some(from_ns),
            told: Some(told),
            ..Self::default()
        }
    }

    /// Has `sink` tell where its blocks sit, if this seek asks.
    pub(crate) fn tell<'s>(&self, sink: &mut Sink<'s, '_>)
    where
        'a: 's,
    {
        if let Some(told) = self.told {
            sink.tell(told);
        }
        if let Some(timed) = self.timed {
            sink.tell_timed(timed);
        }
        if let Some(harm) = self.harm {
            sink.count_damage(harm);
        }
    }

    /// Whether blocks' own times are asked for.
    pub(crate) fn times(&self) -> bool {
        self.timed.is_some()
    }

    /// This seek, counting damage in `harm`.
    pub(crate) fn counting<'b>(self, harm: &'b Harm) -> Seek<'b>
    where
        'a: 'b,
    {
        Seek {
            harm: Some(harm),
            ..self
        }
    }

    /// The sample at `rate` a second to start at, for a file whose decoder can start at any one:
    /// 0 where no time is asked for, or where blocks' own times are, which such files don't have.
    pub(crate) fn first_sample(&self, rate: u32) -> u64 {
        let from = self.from_ns.filter(|_| !self.times()).unwrap_or(0);
        let sample = u128::from(from) * u128::from(rate) / 1_000_000_000;
        u64::try_from(sample).unwrap_or(u64::MAX)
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
/// so the decoder settles, AC-3 and DTS in a program stream from where its clock does, and
/// Monkey's Audio and Musepack files from the very sample; other files are decoded from their
/// start. In Matroska, whose times are coarser than a sample, a block's place is the nearest whole frame
/// for codecs whose frames all last the same. One thread decodes. `found` is called with the
/// codec before the first block.
pub fn each_block_from<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    from_ns: u64,
    mut found: impl FnMut(&Codec),
    mut each: impl FnMut(&Audio<'_>, &[u32], i64) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let told = Cell::new(0);
    let seek = Seek::telling(from_ns, &told);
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

/// Decodes audio stream `stream` of the Matroska file in `source` as [`each_block_from`] does, from
/// the cluster that starts at byte `cluster` of the file, as a cue or
/// `pieria_mkv::cluster_after` gives it: for places the file has no cue for, and for a caller
/// that chose the cue itself. Its first blocks may not have settled, as after any seek. Refused
/// for other containers.
pub fn each_block_at_cluster<S: Source + Sync + ?Sized>(
    source: &S,
    stream: usize,
    limits: &Limits,
    cluster: u64,
    mut each: impl FnMut(&Audio<'_>, &[u32], i64) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let told = Cell::new(0);
    let seek = Seek {
        cluster: Some(cluster),
        ..Seek::telling(0, &told)
    };
    let (chosen, _) = crate::choose(source, Some(stream), limits)?;
    if !chosen.has_clusters() {
        return Err(crate::unsupported("clusters in a file that isn't Matroska"));
    }
    let mut each = |audio: &Audio<'_>, speakers: &[u32]| each(audio, speakers, told.get());
    decode(
        source,
        Some(stream),
        limits,
        Threads::ONE,
        &seek,
        &mut |_| {},
        &mut each,
    )
}

/// Blocks' own times leave the count of samples only past this many seconds, as packets' times are
/// rounded, and up to this many: further away is another recording that follows on the first.
const SLIP: f64 = 0.003;
const SPLICE: f64 = 60.0;

/// Decodes audio stream `stream` of the transport or program stream in `source` as
/// [`each_block_from`] does, but has blocks sit where their packets' times put them: where frames
/// were lost, those after them come as much later, rather than at once. Refused for other
/// containers.
pub fn each_block_placed<S: Source + Sync + ?Sized>(
    source: &S,
    stream: usize,
    limits: &Limits,
    from_ns: u64,
    mut each: impl FnMut(&Audio<'_>, &[u32], i64) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let (chosen, _) = crate::choose(source, Some(stream), limits)?;
    if !chosen.has_packet_times() {
        return Err(crate::unsupported("packets' times in such a file"));
    }
    let (told, timed) = (Cell::new(0), Cell::new(None));
    let seek = Seek {
        timed: Some(&timed),
        ..Seek::telling(from_ns, &told)
    };
    // Where the packets' times count from, and how far what's lost moved the count of samples.
    let mut from: Option<f64> = None;
    let mut moved = 0i64;
    let mut each = |audio: &Audio<'_>, speakers: &[u32]| {
        let rate = match audio {
            Audio::Int(b) => b.sample_rate,
            Audio::Float(b) => b.sample_rate,
        };
        let counted = told.get().saturating_add(moved);
        if let Some(timed) = timed.get() {
            let base = *from.get_or_insert(counted as f64 - timed.at);
            let off = base + timed.at - counted as f64;
            let seconds = off.abs() / f64::from(rate.max(1));
            if seconds > SPLICE {
                from = Some(counted as f64 - timed.at);
            } else if seconds > SLIP {
                moved = moved.saturating_add(off.round() as i64);
            }
        }
        each(audio, speakers, told.get().saturating_add(moved))
    };
    decode(
        source,
        Some(stream),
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
