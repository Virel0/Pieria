//! An audio stream of an AVI file, its chunks decoded in file order: MP3 and the other MPEG audio
//! layers, AC-3, DTS and AAC with ADTS headers as one run of frames, whatever chunks they were cut
//! into, and PCM and AAC without headers a chunk at a time.
//!
//! AVI stores no times. A stream's header says how long one of its samples lasts, and what's a
//! sample: a set number of bytes, or a chunk (`docs/observations/avi.md`). PCM is placed by its
//! own samples. Where a chunk is a frame of the codec, its number places it, so one that doesn't
//! decode leaves the later ones where they are. Compressed audio counted in bytes is placed by the
//! samples decoded, with those of the bytes stepped over: its header's byte rate is a rounded one,
//! or an average of frames that vary, and isn't followed.

use std::cell::Cell;
use std::ops::ControlFlow;

use pieria_avi::{Avi, Format, Index, Stream, Timeline, WaveFormat, each_chunk};
use pieria_core::{Error, Limits, Source};
use pieria_pcm::Audio;
use pieria_probe::Codec;

use crate::frames::{ByteStream, Frames, Tally};
use crate::sink::{By, Count, Each, Sink, Trim};
use crate::window::Seek;
use crate::{speakers, unsupported};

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
    let count = input.count(codec)?;
    let start = seek
        .read_from_ns()
        .and_then(|ns| input.before(count?, ns))
        .unwrap_or_default();
    let mut frames = input.frames(codec)?;
    frames.seek_dts(start.offset > 0);
    let mut sink = Sink::new(each, Trim::default());
    seek.tell(&mut sink);
    if let Some(count) = count {
        sink.count(count);
    }
    let mut tally = Tally::default();
    input.read(&mut frames, start, &mut sink, &mut tally)?;
    tally.verdict()?;
    Ok(sink.samples)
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

/// The chunk a decode starts at: its data's place in the file, and the samples of PCM before it.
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
        let wave = self.wave;
        Ok(match codec {
            Codec::Pcm => {
                let encoding =
                    pieria_pcm::tracks::wave_format(wave.format_tag, wave.bits_per_sample)
                        .ok_or(unsupported("an AVI file's PCM sample size"))?;
                let channels = u8::try_from(wave.channels)
                    .ok()
                    .filter(|&c| c > 0 && wave.samples_per_sec > 0)
                    .ok_or(unsupported("an AVI file's PCM channels or rate"))?;
                if u64::from(channels) * u64::from(encoding.bytes()) != self.block() {
                    return Err(unsupported(
                        "PCM in blocks other than one sample per channel",
                    ));
                }
                let rate = wave.samples_per_sec;
                let decoder = pieria_pcm::Decoder::new(encoding, channels, rate, *self.limits);
                let mask = wave.extensible.map_or(0, |e| e.channel_mask);
                Frames::Pcm(decoder, speakers::wavpack(mask, channels))
            }
            Codec::Mp3 | Codec::Mp2 | Codec::Mp1 => Frames::mp3(),
            Codec::Ac3 | Codec::Eac3 => Frames::ac3(),
            Codec::Dts => Frames::dts(),
            // Some writers store ADTS frames beside a setup of their own. A raw frame never starts
            // as one does: its first element would be the one that ends it.
            Codec::Aac if wave.extra.is_empty() || self.starts_with_adts()? => Frames::adts(),
            Codec::Aac => Frames::aac(&wave.extra)?,
            _ => return Err(unsupported("a codec Pieria doesn't decode in AVI")),
        })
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

    /// Decodes the stream from `start` on, saying with each chunk its number, or for PCM that of
    /// its first sample. Gives the bytes the last frame of a run took, and those stepped over right
    /// before it.
    fn read(
        &self,
        frames: &mut Frames,
        start: Start,
        sink: &mut Sink<'_, '_>,
        tally: &mut Tally,
    ) -> Result<(usize, usize), Error> {
        let first = u64::from(self.stream.start);
        let pcm = matches!(frames, Frames::Pcm(..));
        if !in_a_run(frames) {
            let mut samples = start.samples;
            self.each(start.offset, |c| {
                let number = if pcm { samples } else { c.time - first };
                samples = samples.saturating_add(c.data.len() as u64 / self.block());
                sink.state(number);
                let flow = frames.packet(&c.data, sink, tally);
                pieria_core::buffers::give(c.data);
                flow
            })?;
            return Ok((0, 0));
        }
        let mut stream = ByteStream::default();
        let mut stopped = false;
        self.each(start.offset, |c| {
            stream.push_stated(&c.data, Some(c.time - first), self.limits)?;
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

    /// How the stream's audio is counted, from its header and the first block it decodes to; none
    /// where it decodes to nothing.
    fn count(&self, codec: &Codec) -> Result<Option<Count>, Error> {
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
        let taken = self.read(&mut frames, Start::default(), &mut sink, &mut tally)?;
        let Some((len, rate)) = block.get() else {
            return Ok(None);
        };
        // A sample of the stream's clock, in the audio's.
        let (scale, per_second) = (f64::from(self.stream.scale), self.stream.rate.max(1));
        let ticks = scale * f64::from(rate) / f64::from(per_second);
        let by = match self.stream.sample_size {
            _ if *codec == Codec::Pcm => By::Samples,
            0 if (ticks - len as f64).abs() <= len as f64 * SAME => By::Frames(len),
            _ => {
                // A stream cut out of another may start within a frame.
                let (frame, before) = (taken.0 as u64, taken.1 as u64);
                let next = if before < frame {
                    before * len / frame
                } else {
                    0
                };
                By::Blocks { next, len }
            }
        };
        Ok(Some(Count {
            from: f64::from(self.stream.start) * ticks,
            rate,
            by,
        }))
    }

    /// The last chunk that starts at or before `ns` nanoseconds on the file's timeline, where
    /// `count` says when chunks start and the file stores all later ones after it.
    fn before(&self, count: Count, ns: u64) -> Option<Start> {
        let wanted = ns as f64 * f64::from(count.rate) / 1e9 - count.from;
        let entries = self.index.streams.get(self.place)?;
        let mut clock = Timeline::new(self.stream);
        let (mut samples, mut found) = (0u64, None);
        for (n, entry) in entries.iter().enumerate() {
            let Some((time, _)) = clock.place(entry.size) else {
                continue;
            };
            let at = match count.by {
                By::Samples => samples,
                By::Frames(len) => (time - u64::from(self.stream.start)).saturating_mul(len),
                By::Blocks { .. } => return None,
            };
            if at as f64 > wanted {
                break;
            }
            let offset = entry.offset;
            found = Some((n, Start { offset, samples }));
            samples = samples.saturating_add(u64::from(entry.size) / self.block());
        }
        let (n, start) = found?;
        let later = entries.get(n..).unwrap_or_default();
        later
            .iter()
            .all(|e| e.size == 0 || e.offset >= start.offset)
            .then_some(start)
    }
}

/// Whether the stream's frames say where they end, so that a writer may cut them anywhere: AAC's
/// do in ADTS alone.
fn in_a_run(frames: &Frames) -> bool {
    match frames {
        Frames::Ac3(..) | Frames::Dts(..) | Frames::Mp3(..) => true,
        Frames::Aac(frames) => frames.adts,
        _ => false,
    }
}

/// How far a stream's tick may be from a frame of its codec, as a part of it, to be meant as one:
/// some writers round it to a microsecond.
const SAME: f64 = 0.001;
