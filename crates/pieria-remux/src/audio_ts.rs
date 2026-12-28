//! An audio track copied alone into MPEG-TS segments, as ffmpeg's HLS muxer writes a copy of
//! audio with no video (`docs/decisions/ts-audio-only.md`): a segment starts at the first frame
//! shown at or after its start time, and each segment is one transport stream, its tables
//! first and the audio held for grouping written out at its end. The clock reference rides on
//! the audio's own packets. The bytes are handed on as they gather, a few tens of KiB at a
//! time, so memory stays the same however long a segment runs.

mod durations;

pub(crate) use durations::samples_per_frame;

use pieria_core::Error;
use pieria_probe::{Details, Stream};
use pieria_ts::{StreamSetup, Writer};

use crate::sample_times::SampleTimes;
use crate::time::rescale;
use crate::ts::{CLOCK, FIRST_PID, audio, language};
use crate::{File, Packet};

use durations::Durations;

/// How many bytes gather before they're handed on.
pub const HAND_ON: usize = 64 * 1024;

/// The most bytes [`AudioTs::held`] can come to: fewer than [`HAND_ON`] gathered, then one
/// frame's PES packet of up to 64 KiB in transport packets (67,116 bytes) and the tables.
pub const HELD_AT_MOST: usize = HAND_ON + 68 * 1024;

/// Writes an audio-only copy's segments.
#[derive(Debug)]
pub struct AudioTs {
    writer: Writer,
    times: SampleTimes,
    /// The track's ticks per second.
    timescale: u32,
    durations: Durations,
    /// The stream's samples a second, and whether its first frame has come.
    rate: Option<u32>,
    first_seen: bool,
    /// How far every time moves, in 90 kHz ticks.
    offset: i64,
    /// Each segment's start, in 90 kHz ticks.
    starts: Vec<i64>,
    /// The segment the copy starts with.
    first: usize,
    /// The segment being written: its number and its first frame's time.
    open: Option<(usize, i64)>,
    /// The segment's frames' durations, in 90 kHz ticks, added up.
    lasted: i64,
    /// The bytes gathered for the segment being written.
    out: Vec<u8>,
    /// The last bytes of the segment just finished, kept apart while the next one starts.
    done: Vec<u8>,
    /// Whether `out` was handed on, to be emptied before the next frame.
    handed: bool,
}

/// What writing a frame gives back: bytes for the segments, in order.
#[derive(Debug, PartialEq, Eq)]
pub struct Step<'a> {
    /// The segment this frame ended, with its length, and its last bytes, which go before it's
    /// finished.
    pub ended: Option<Ended<'a>>,
    /// Bytes for the segment now open, when enough have gathered: its number and the bytes.
    pub bytes: Option<(usize, &'a [u8])>,
}

/// A finished segment's end.
#[derive(Debug, PartialEq, Eq)]
pub struct Ended<'a> {
    /// Its number.
    pub segment: usize,
    /// Its length in 90 kHz ticks: from its first frame to the next segment's; for the last,
    /// its frames' durations added up, as ffmpeg's lists give them.
    pub length: i64,
    /// Its last bytes.
    pub bytes: &'a [u8],
}

impl AudioTs {
    /// Sets up the copy of the audio track `id` of `file`, whose report is `stream`, into
    /// segments starting at `starts_ns` (nanoseconds on the file's timeline, rising), from
    /// segment `first` on, every time moved by `offset_ns` (on top of the 1.4 s the writer
    /// adds, as ffmpeg's muxer does).
    pub fn new(
        file: &File<'_>,
        id: u64,
        stream: &Stream,
        starts_ns: &[i64],
        first: usize,
        offset_ns: i64,
    ) -> Result<Self, Error> {
        let setup = StreamSetup {
            pid: FIRST_PID,
            codec: audio(file, id, stream)?,
            language: language(file, id, stream),
        };
        let timescale = crate::audio_clock(file, id)?.timescale;
        let rate = match &stream.details {
            Details::Audio(a) => a.sample_rate,
            _ => None,
        };
        let to_clock = |ns: i64| rescale(ns, 1_000_000_000, CLOCK);
        Ok(Self {
            writer: Writer::new(&[setup])?,
            times: SampleTimes::new(timescale, rate, samples_per_frame(stream)),
            timescale,
            durations: Durations::new(
                stream,
                timescale,
                matches!(file, File::Mp4(_)),
                crate::input::samples_last_alike(file, id),
            ),
            rate,
            first_seen: false,
            offset: to_clock(offset_ns),
            starts: starts_ns.iter().map(|&ns| to_clock(ns)).collect(),
            first,
            open: None,
            lasted: 0,
            out: Vec::new(),
            done: Vec::new(),
            handed: false,
        })
    }

    /// Writes the next frame, in the track's order, into its segment. From the first segment,
    /// every frame from the file's start goes in it; from a later one, frames shown before its
    /// start are dropped. A start that no frame is shown at or after before the next start is
    /// refused: its segment would be empty.
    pub fn push(&mut self, packet: &Packet) -> Result<Step<'_>, Error> {
        if std::mem::take(&mut self.handed) {
            self.out.clear();
        }
        self.done.clear();
        if !std::mem::replace(&mut self.first_seen, true) {
            self.durations
                .first_frame(packet, self.rate, self.timescale);
        }
        let time = self.times.next(packet.pts);
        let (as_first, given) = self.durations.of(packet, self.timescale);
        let in_clock = |d: i64| rescale(d, self.timescale, CLOCK);
        let Some(segment) = self.segment_of(time) else {
            return Ok(Step {
                ended: None,
                bytes: None,
            });
        };
        let ended = match self.open {
            Some((n, _)) if segment != n + 1 && segment != n => return Err(empty()),
            None if segment != self.first => return Err(empty()),
            Some((n, start)) if n != segment => Some((n, time.saturating_sub(start))),
            _ => None,
        };
        if ended.is_some() {
            self.writer.end_chunk(&mut self.out);
            std::mem::swap(&mut self.out, &mut self.done);
        }
        if ended.is_some() || self.open.is_none() {
            self.out.clear();
            self.writer.start_chunk(&mut self.out);
            self.open = Some((segment, time));
            self.lasted = in_clock(as_first).saturating_sub(in_clock(given));
        }
        let at = time.saturating_add(self.offset);
        let frame = pieria_ts::Frame {
            stream: 0,
            pts: at,
            dts: at,
            keyframe: packet.keyframe,
            data: &packet.data,
        };
        self.writer.write_frame(&frame, &mut self.out)?;
        self.lasted = self.lasted.saturating_add(in_clock(given));
        self.handed = self.out.len() >= HAND_ON;
        Ok(Step {
            ended: ended.map(|(segment, length)| Ended {
                segment,
                length,
                bytes: &self.done,
            }),
            bytes: self.handed.then_some((segment, &self.out[..])),
        })
    }

    /// Ends the copy: gives back the end of the segment being written. Refused when the copy
    /// didn't reach the last start, or no frame reached the first, as a segment would be
    /// missing.
    pub fn finish(&mut self) -> Result<Ended<'_>, Error> {
        if let Some((segment, _)) = self.open
            && segment.saturating_add(1) < self.starts.len()
        {
            return Err(empty());
        }
        self.finish_cut()
    }

    /// [`finish`](Self::finish) for a file cut short ([`crate::cut_short`]): in whichever
    /// segment the file ends. Refused when no frame reached the first.
    pub fn finish_cut(&mut self) -> Result<Ended<'_>, Error> {
        if std::mem::take(&mut self.handed) {
            self.out.clear();
        }
        let (segment, _) = self.open.take().ok_or_else(empty)?;
        self.writer.end_chunk(&mut self.out);
        Ok(Ended {
            segment,
            length: self.lasted.max(0),
            bytes: &self.out,
        })
    }

    /// The bytes gathered for the segment being written and not yet handed on: what the copy
    /// holds in memory beyond the frame being read.
    pub fn held(&self) -> usize {
        self.out.len().saturating_add(self.done.len())
    }

    /// The segment a frame at `time` goes in: the last whose start it's at or past, or the one
    /// already open; none before the copy's first segment starts.
    fn segment_of(&self, time: i64) -> Option<usize> {
        let reached = self.starts.partition_point(|&s| s <= time);
        let open = self.open.map(|(n, _)| n);
        let latest = reached.checked_sub(1).filter(|&n| n >= self.first);
        match (open, latest) {
            (Some(n), Some(m)) => Some(n.max(m)),
            (Some(n), None) => Some(n),
            (None, Some(m)) => Some(m),
            (None, None) => (self.first == 0).then_some(0),
        }
    }
}

fn empty() -> Error {
    Error::Invalid {
        at: 0,
        what: "a start time no frame of the stream is shown from before the next start",
    }
}

#[cfg(test)]
mod tests;
