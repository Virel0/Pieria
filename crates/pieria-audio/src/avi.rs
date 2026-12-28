//! An audio stream of an AVI file, its chunks decoded in file order: MP3 and the other MPEG audio
//! layers, AC-3, DTS and AAC with ADTS headers as one run of frames, whatever chunks they were cut
//! into, and PCM and AAC without headers a chunk at a time.
//!
//! AVI stores no times. A stream's header says how long one of its samples lasts, and what's a
//! sample: a set number of bytes, or a chunk (`docs/observations/avi.md`). PCM is placed by its
//! own samples. The frames of a codec follow one another, however many a chunk holds and whatever
//! the header says of its rate, and only where some don't decode is it worked out how many
//! ([`holes`]), so that the later ones stay where they are.

use std::cell::Cell;
use std::ops::ControlFlow;

use pieria_avi::{Avi, Entry, Format, Index, Stream, Timeline, WaveFormat, each_chunk, read_chunk};
use pieria_core::{Error, Limits, Source};
use pieria_pcm::Audio;
use pieria_probe::Codec;

use crate::frames::{ByteStream, Frames, Tally};
use crate::sink::{By, Count, Each, Sink, Trim};
use crate::stream::Last;
use crate::window::Seek;
use crate::{speakers, unsupported};

mod holes;

use holes::Holes;

/// Decodes the stream numbered `id` of the AVI file in `source`, whose codec is `codec`, and says
/// how many samples per channel it handed out. Where `seek` gives a time, PCM and streams of a
/// frame a chunk are read from the last chunk before it, and others from the stream's start.
pub(crate) fn decode<S: Source + ?Sized>(
    source: &S,
    id: u64,
    codec: &Codec,
    limits: &Limits,
    seek: &Seek<'_>,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let avi = pieria_avi::read(source, limits)?;
    let index = pieria_avi::read_index(source, &avi, limits)?;
    let input = Input::new((source, limits), (&avi, &index), id)?;
    let counted = input.count(codec)?;
    let mut frames = input.frames(codec)?;
    let framing = frames.framing();
    let start = match (seek.read_from_ns(), &counted) {
        (Some(ns), Some((count, true))) => input.before(count, codec, ns)?,
        _ => None,
    };
    let start = start.unwrap_or_default();
    frames.seek_dts(start.offset > 0);
    let mut holes = Holes::new(&input, framing, counted.as_ref(), start.offset);
    let mut sink = Sink::new(each, Trim::default());
    seek.tell(&mut sink);
    if let Some((mut count, _)) = counted {
        if let (By::Blocks { next, .. }, true) = (&mut count.by, start.offset > 0) {
            *next = start.samples;
        }
        sink.count(count, &mut holes);
    }
    let mut tally = Tally::default();
    input.read(&mut frames, start, &mut sink, &mut tally)?;
    tally.verdict()?;
    Ok(sink.samples)
}

/// The decoder at the start of a stream of `codec` whose format is `wave`, as AVI and ASF give one;
/// `adts` says whether its first frame has an ADTS header.
pub(crate) fn decoder(
    wave: &WaveFormat,
    codec: &Codec,
    limits: &Limits,
    adts: impl FnOnce() -> Result<bool, Error>,
) -> Result<Frames, Error> {
    Ok(match codec {
        Codec::Pcm => {
            let encoding = pieria_pcm::tracks::wave_format(wave.format_tag, wave.bits_per_sample)
                .ok_or(unsupported("a PCM stream's sample size"))?;
            let channels = u8::try_from(wave.channels)
                .ok()
                .filter(|&c| c > 0 && wave.samples_per_sec > 0)
                .ok_or(unsupported("a PCM stream's channels or rate"))?;
            if u32::from(channels) * u32::from(encoding.bytes())
                != u32::from(wave.block_align).max(1)
            {
                return Err(unsupported(
                    "PCM in blocks other than one sample per channel",
                ));
            }
            let rate = wave.samples_per_sec;
            let decoder = pieria_pcm::Decoder::new(encoding, channels, rate, *limits);
            let mask = wave.extensible.map_or(0, |e| e.channel_mask);
            Frames::Pcm(decoder, speakers::wavpack(mask, channels))
        }
        Codec::Mp3 | Codec::Mp2 | Codec::Mp1 => Frames::mp3(),
        Codec::Ac3 | Codec::Eac3 => Frames::ac3(),
        Codec::Dts => Frames::dts(),
        // Some writers store ADTS frames beside a setup of their own. A raw frame never starts
        // as one does: its first element would be the one that ends it.
        Codec::Aac if wave.extra.is_empty() || adts()? => Frames::adts(),
        Codec::Aac => {
            let mut frames = Frames::aac(&wave.extra)?;
            frames.several_to_a_packet();
            frames
        }
        _ => return Err(unsupported("a codec Pieria doesn't decode in AVI or ASF")),
    })
}

/// The stream read.
struct Input<'a, S: ?Sized> {
    source: &'a S,
    limits: &'a Limits,
    avi: &'a Avi,
    index: &'a Index,
    /// Its place among the file's.
    place: usize,
    stream: &'a Stream,
    wave: &'a WaveFormat,
}

/// The chunk a decode starts at: its data's place in the file, and the samples before it.
#[derive(Debug, Clone, Copy, Default)]
struct Start {
    offset: u64,
    samples: u64,
}

impl<'a, S: Source + ?Sized> Input<'a, S> {
    fn new(
        (source, limits): (&'a S, &'a Limits),
        (avi, index): (&'a Avi, &'a Index),
        id: u64,
    ) -> Result<Self, Error> {
        let missing = unsupported("a stream the file doesn't have");
        let place = usize::try_from(id).map_err(|_| missing.clone())?;
        let stream = avi.streams.get(place).ok_or(missing)?;
        let Format::Audio(wave) = &stream.format else {
            return Err(unsupported("a stream that isn't audio"));
        };
        Ok(Self {
            source,
            limits,
            avi,
            index,
            place,
            stream,
            wave,
        })
    }

    /// The bytes of a sample of every channel.
    fn block(&self) -> u64 {
        u64::from(self.wave.block_align).max(1)
    }

    /// The decoder for the stream, at its start.
    fn frames(&self, codec: &Codec) -> Result<Frames, Error> {
        decoder(self.wave, codec, self.limits, || self.starts_with_adts())
    }

    fn starts_with_adts(&self) -> Result<bool, Error> {
        let mut found = false;
        self.each(0, |c| {
            found = pieria_headers::aac::parse_adts(&c.data).is_ok();
            Ok(ControlFlow::Break(()))
        })?;
        Ok(found)
    }

    /// Calls `each` with the stream's chunks whose data starts at `from` or after it.
    fn each(
        &self,
        from: u64,
        each: impl FnMut(pieria_avi::Chunk) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        let (source, avi, index) = (self.source, self.avi, self.index);
        each_chunk(source, avi, index, &[self.place], from, self.limits, each)
    }

    /// Decodes the stream from `start` on, saying with each chunk its place in the file, or for PCM
    /// the number of its first sample. Gives the last frame of a run.
    fn read(
        &self,
        frames: &mut Frames,
        start: Start,
        sink: &mut Sink<'_, '_>,
        tally: &mut Tally,
    ) -> Result<Last, Error> {
        if frames.framing().is_none() {
            self.read_whole(frames, start, sink, tally)?;
            return Ok(Last::default());
        }
        let mut stream = ByteStream::default();
        let mut stopped = false;
        self.each(start.offset, |c| {
            stream.push_stated(&c.data, Some(c.offset), self.limits)?;
            pieria_core::buffers::give(c.data);
            let flow = stream.drain(frames, sink, tally, false)?;
            stopped = flow.is_break();
            Ok(flow)
        })?;
        if !stopped {
            let _: ControlFlow<()> = stream.drain(frames, sink, tally, true)?;
        }
        Ok(stream.last())
    }

    /// [`Self::read`] for PCM and AAC without headers, whose chunks hold whole frames.
    fn read_whole(
        &self,
        frames: &mut Frames,
        start: Start,
        sink: &mut Sink<'_, '_>,
        tally: &mut Tally,
    ) -> Result<(), Error> {
        let pcm = matches!(frames, Frames::Pcm(..));
        // The frames the last chunk that decoded whole held.
        let mut whole = 1;
        let mut samples = start.samples;
        self.each(start.offset, |c| {
            sink.state(if pcm { samples } else { c.offset });
            samples = samples.saturating_add(c.data.len() as u64 / self.block());
            let (decoded, lost) = (tally.decoded, tally.lost);
            let flow = frames.packet(&c.data, sink, tally)?;
            pieria_core::buffers::give(c.data);
            let decoded = tally.decoded - decoded;
            if tally.lost == lost {
                whole = decoded.max(1);
            } else {
                sink.missed(whole.saturating_sub(decoded));
            }
            Ok(flow)
        })
    }

    /// How the stream's audio is counted, from its header and the first block it decodes to, and
    /// whether that says when each chunk starts, as where a chunk is a frame of the codec; none where it
    /// decodes to nothing.
    fn count(&self, codec: &Codec) -> Result<Option<(Count, bool)>, Error> {
        let block = Cell::new(None);
        let mut each = |audio: &Audio<'_>, _: &[u32]| {
            let rate = match audio {
                Audio::Int(b) => b.sample_rate,
                Audio::Float(b) => b.sample_rate,
            };
            block.set(Some((audio.len() as u64, rate)));
            Ok(ControlFlow::Break(()))
        };
        let mut sink = Sink::new(&mut each, Trim::default());
        let mut tally = Tally::default();
        let mut frames = self.frames(codec)?;
        let first = self.read(&mut frames, Start::default(), &mut sink, &mut tally)?;
        let Some((len, rate)) = block.get() else {
            return Ok(None);
        };
        // A sample of the stream's clock, in the audio's.
        let (scale, per_second) = (f64::from(self.stream.scale), self.stream.rate.max(1));
        let ticks = scale * f64::from(rate) / f64::from(per_second);
        let same = (ticks - len as f64).abs() <= len as f64 * SAME;
        let by_chunk = *codec == Codec::Pcm || self.stream.sample_size == 0 && same;
        let by = if *codec == Codec::Pcm {
            By::Samples
        } else {
            // A stream cut out of another may start within a frame.
            let (frame, before) = (first.bytes as u64, first.skipped.bytes as u64);
            let next = if !by_chunk && before < frame {
                before * len / frame
            } else {
                0
            };
            By::Blocks { next, len }
        };
        let from = f64::from(self.stream.start) * ticks;
        Ok(Some((Count { from, rate, by }, by_chunk)))
    }

    /// The last chunk that starts at or before `ns` nanoseconds on the file's timeline, where
    /// `count` and the chunks' numbers say when chunks start and the file stores all later ones
    /// after it.
    fn before(&self, count: &Count, codec: &Codec, ns: u64) -> Result<Option<Start>, Error> {
        let wanted = ns as f64 * f64::from(count.rate) / 1e9 - count.from;
        let Some(entries) = self.index.streams.get(self.place) else {
            return Ok(None);
        };
        let mut clock = Timeline::new(self.stream);
        let (mut samples, mut found) = (0u64, None);
        for (n, entry) in entries.iter().enumerate() {
            let Some((time, _)) = clock.place(entry.size) else {
                continue;
            };
            let at = match count.by {
                By::Samples => samples,
                By::Blocks { len, .. } => (time - u64::from(self.stream.start)).saturating_mul(len),
            };
            if at as f64 > wanted {
                break;
            }
            let offset = entry.offset;
            found = Some((
                n,
                Start {
                    offset,
                    samples: at,
                },
            ));
            samples = samples.saturating_add(u64::from(entry.size) / self.block());
        }
        let Some((n, start)) = found else {
            return Ok(None);
        };
        let (earlier, later) = entries.split_at(n.min(entries.len()));
        let ordered = later
            .iter()
            .all(|e| e.size == 0 || e.offset >= start.offset);
        let sure = match count.by {
            By::Samples => true,
            By::Blocks { .. } => ordered && self.a_frame_each(earlier, later, codec)?,
        };
        Ok((ordered && sure).then_some(start))
    }

    /// Whether some of the chunks `earlier`, spread over them, and the first of `later` hold a
    /// frame each, whatever the header says.
    fn a_frame_each(
        &self,
        earlier: &[Entry],
        later: &[Entry],
        codec: &Codec,
    ) -> Result<bool, Error> {
        let mut frames = self.frames(codec)?;
        let every = earlier.len().div_ceil(LOOKED_AT).max(1);
        let some = earlier.iter().step_by(every).chain(later.first());
        for entry in some.filter(|e| e.size > 0) {
            if entry.size > BIGGEST {
                return Ok(false);
            }
            let data = read_chunk(self.source, entry, self.limits)?;
            let one = frames.hold_one(&data);
            pieria_core::buffers::give(data);
            if !one {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// How many chunks are looked into for whether each holds a frame, and the biggest looked into: more
/// than a frame of any codec takes.
const LOOKED_AT: usize = 64;
const BIGGEST: u32 = 64 << 10;

/// How far a stream's tick may be from a frame of its codec, as a part of it, to be meant as one:
/// some writers round it to a microsecond.
const SAME: f64 = 0.001;
