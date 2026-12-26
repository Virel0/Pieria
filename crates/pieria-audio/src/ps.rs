//! An audio stream of an MPEG program stream, its PES packets decoded in file order: AC-3,
//! E-AC-3, DTS, MPEG audio and AAC (ADTS) as one run of frames, whatever packets they were cut
//! into, and DVD's LPCM a packet at a time.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_pcm::tracks::DvdDecoder;
use pieria_probe::Codec;
use pieria_ts::ps::{Chunk, ProgramStream, each_chunk, each_chunk_from};

use crate::frames::{ByteStream, Frames, Tally};
use crate::sink::{Each, Sink, Trim};
use crate::unsupported;
use crate::window::Seek;

/// Decodes the stream numbered `id` of the program stream in `source`, whose codec is `codec`,
/// and says how many samples per channel it handed out. Where `seek` asks, the first block is
/// placed by the presentation time of its packet, and later ones by counting, on through where
/// the clock starts again. AC-3 and DTS, whose packets say where their frames start, are read
/// from a little before the time asked for, and others from the stream's start.
pub(crate) fn decode<S: Source + ?Sized>(
    source: &S,
    id: u64,
    codec: &Codec,
    limits: &Limits,
    seek: &Seek<'_>,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let ps = pieria_ts::ps::read(source, limits)?;
    let id = u16::try_from(id).map_err(|_| Error::Invalid {
        at: 0,
        what: "a stream number out of range",
    })?;
    let mut frames = match codec {
        Codec::Ac3 | Codec::Eac3 => Frames::ac3(),
        Codec::Dts => Frames::dts(),
        Codec::Mp3 | Codec::Mp2 | Codec::Mp1 => Frames::mp3(),
        Codec::Aac => Frames::adts(),
        Codec::Pcm => Frames::Dvd(DvdDecoder::new(*limits), Vec::new()),
        _ => {
            return Err(unsupported(
                "a codec Pieria doesn't decode in a program stream",
            ));
        }
    };
    let mut sink = Sink::new(each, Trim::default());
    seek.tell(&mut sink);
    let first = ps.streams.iter().find(|s| s.id == id);
    let first = first.and_then(|s| s.first_pts);
    sink.times_from(first.map(stored));
    let mut start = Start::default();
    if seek.from_ns.is_some() {
        if matches!(frames, Frames::Ac3(..) | Frames::Dts(..)) {
            start = Start::before(source, &ps, id, seek)?;
        }
        if let Some(pts) = start.pts.or(first) {
            sink.place_at_time(pts, CLOCK);
        }
    }
    let mut tally = Tally::default();
    if matches!(frames, Frames::Dvd(..)) {
        each_chunk(source, &ps, id, |c| {
            if let Frames::Dvd(decoder, _) = &mut frames
                && c.restarts
            {
                decoder.restart();
            }
            if let Some(pts) = c.pts {
                sink.state(stored(pts));
            }
            frames.packet(c.data, &mut sink, &mut tally)
        })?;
    } else {
        let mut stream = ByteStream::default();
        let mut stopped = false;
        each_chunk_from(source, &ps, id, start.from, |c| {
            stream.push_stated(start.data(c), c.pts.map(stored), limits)?;
            let flow = stream.drain(&mut frames, &mut sink, &mut tally, false)?;
            stopped = flow.is_break();
            Ok(flow)
        })?;
        if !stopped {
            let _: ControlFlow<()> = stream.drain(&mut frames, &mut sink, &mut tally, true)?;
        }
    }
    tally.verdict()?;
    Ok(sink.samples)
}

/// Where a stream is read from.
struct Start {
    /// The time to read from, in ticks: the least there is, for the stream's start.
    from: i64,
    /// The packet to begin with, at the first frame that starts in it, and its time. None
    /// begins with the first.
    offset: u64,
    pts: Option<i64>,
}

impl Default for Start {
    fn default() -> Self {
        Self {
            from: i64::MIN,
            offset: 0,
            pts: None,
        }
    }
}

impl Start {
    /// The first packet that says when and where a frame starts from a little before the time
    /// `seek` reads from, or the stream's start where the clock leads to none before the time
    /// asked for.
    fn before<S: Source + ?Sized>(
        source: &S,
        ps: &ProgramStream,
        id: u16,
        seek: &Seek<'_>,
    ) -> Result<Self, Error> {
        let ticks = |ns: u64| i64::try_from(u128::from(ns) * 90_000 / 1_000_000_000).ok();
        let (Some(read), Some(asked)) = (
            seek.read_from_ns().and_then(ticks),
            seek.from_ns.and_then(ticks),
        ) else {
            return Ok(Self::default());
        };
        // Packets come some time before they play: a second is more than muxers were seen to give.
        let from = read.saturating_sub(CLOCK as i64);
        let mut found = Self::default();
        each_chunk_from(source, ps, id, from, |c| {
            let (Some(pts), Some(_)) = (c.pts, c.frame_at) else {
                return Ok(ControlFlow::Continue(()));
            };
            if pts <= asked {
                found = Self {
                    from,
                    offset: c.offset,
                    pts: Some(pts),
                };
            }
            Ok(ControlFlow::Break(()))
        })?;
        Ok(found)
    }

    /// What of packet `c` is read.
    fn data<'a>(&self, c: &Chunk<'a>) -> &'a [u8] {
        if self.pts.is_none() || c.offset > self.offset {
            return c.data;
        }
        let at = c.frame_at.filter(|_| c.offset == self.offset);
        at.and_then(|at| c.data.get(at..)).unwrap_or_default()
    }
}

/// `pts`, on the file's timeline, as its 33-bit clock has it: what a time's place is worked out from
/// ([`Timed::by_pts`](crate::sink::Timed::by_pts)).
fn stored(pts: i64) -> u64 {
    pts.rem_euclid(1 << 33).unsigned_abs()
}

/// A program stream's clock, in ticks a second.
const CLOCK: u64 = 90_000;
