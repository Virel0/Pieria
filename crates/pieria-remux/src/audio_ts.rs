//! An audio track copied alone into MPEG-TS segments, as ffmpeg's HLS muxer writes a copy of
//! audio with no video (`docs/decisions/ts-audio-only.md`): a segment starts at the first frame
//! shown at or after its start time, and each segment is one transport stream, its tables
//! first and the audio held for grouping written out at its end. The clock reference rides on
//! the audio's own packets.

use pieria_core::Error;
use pieria_probe::{AudioProfile, Codec, Details, Stream};
use pieria_ts::{StreamSetup, Writer};

use crate::sample_times::SampleTimes;
use crate::time::rescale;
use crate::ts::{CLOCK, FIRST_PID, audio};
use crate::{File, Packet};

/// Writes an audio-only copy's segments.
#[derive(Debug)]
pub struct AudioTs {
    writer: Writer,
    times: SampleTimes,
    /// The track's ticks per second.
    timescale: u32,
    /// Where each frame's duration comes from, for the list's lengths.
    durations: Durations,
    /// How far every time moves, in 90 kHz ticks.
    offset: i64,
    /// Each segment's start, in 90 kHz ticks.
    starts: Vec<i64>,
    /// The segment the copy starts with.
    first: usize,
    /// The segment being written: its number and its first frame's time.
    open: Option<(usize, i64)>,
    /// The stored durations of the segment's frames, in 90 kHz ticks, added up, and how many.
    lasted: (i64, usize),
    /// The stored duration of the frame before the segment's first, if any.
    before: Option<i64>,
    /// The stored duration of the last frame handed over, if any.
    previous: Option<i64>,
    /// The segment being written.
    out: Vec<u8>,
    /// The segment last finished, kept apart so the next can start while it's handed on.
    done: Vec<u8>,
}

/// A finished segment.
#[derive(Debug, PartialEq, Eq)]
pub struct AudioSegment<'a> {
    /// Its number.
    pub segment: usize,
    /// Its length in 90 kHz ticks: from its first frame to the next segment's; for the last,
    /// its frames' stored durations added up, or for a last segment of a single frame, the
    /// stored duration of the frame before it, as ffmpeg's lists give them.
    pub length: i64,
    /// The transport stream.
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
        let frame = samples_per_frame(stream);
        let mp4 = matches!(file, File::Mp4(_));
        let durations = match (&stream.codec, frame, rate) {
            (Codec::Mp3, Some(frame), Some(rate)) | (Codec::Ac3, Some(frame), Some(rate))
                if mp4 || stream.codec == Codec::Mp3 =>
            {
                Durations::Fixed(rescale(frame, rate, timescale))
            }
            (Codec::Eac3, _, Some(rate)) if mp4 => Durations::Eac3(rate),
            _ => Durations::Stored,
        };
        Ok(Self {
            writer: Writer::new(&[setup])?,
            times: SampleTimes::new(timescale, rate, frame),
            timescale,
            durations,
            offset: to_clock(offset_ns),
            starts: starts_ns.iter().map(|&ns| to_clock(ns)).collect(),
            first,
            open: None,
            lasted: (0, 0),
            before: None,
            previous: None,
            out: Vec::new(),
            done: Vec::new(),
        })
    }

    /// Writes the next frame, in the track's order, into its segment, and gives back the
    /// segment before when this frame starts a new one. From the first segment, every frame
    /// from the file's start goes in it; from a later one, frames shown before its start are
    /// dropped.
    pub fn push(&mut self, packet: &Packet) -> Result<Option<AudioSegment<'_>>, Error> {
        let time = self.times.next(packet.pts);
        let stored = || packet.duration.and_then(|d| i64::try_from(d).ok());
        let ticks = match self.durations {
            Durations::Stored => stored(),
            Durations::Fixed(ticks) => Some(ticks),
            Durations::Eac3(rate) => eac3_samples(&packet.data)
                .map(|n| rescale(n, rate, self.timescale))
                .or_else(stored),
        };
        let duration = ticks.map_or(0, |d| rescale(d, self.timescale, CLOCK));
        let previous = self.previous.replace(duration);
        let Some(segment) = self.segment_of(time) else {
            return Ok(None);
        };
        let finished = match self.open {
            Some((n, start)) if n != segment => Some((n, time.saturating_sub(start))),
            _ => None,
        };
        if finished.is_some() {
            self.writer.end_chunk(&mut self.out);
            std::mem::swap(&mut self.out, &mut self.done);
        }
        if finished.is_some() || self.open.is_none() {
            self.out.clear();
            self.writer.start_chunk(&mut self.out);
            self.open = Some((segment, time));
            self.lasted = (0, 0);
            self.before = previous;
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
        let (sum, frames) = self.lasted;
        self.lasted = (sum.saturating_add(duration), frames.saturating_add(1));
        Ok(finished.map(|(segment, length)| AudioSegment {
            segment,
            length,
            bytes: &self.done,
        }))
    }

    /// Ends the copy: gives back the segment being written, if any.
    pub fn finish(&mut self) -> Option<AudioSegment<'_>> {
        let (segment, _) = self.open.take()?;
        self.writer.end_chunk(&mut self.out);
        let length = match (self.lasted, self.before) {
            ((_, 1), Some(before)) => before,
            ((sum, _), _) => sum,
        };
        Some(AudioSegment {
            segment,
            length: length.max(0),
            bytes: &self.out,
        })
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

/// Where the list's lengths take a frame's duration from: as ffmpeg's own reading of the file
/// gives it, observed. That's the file's (a Matroska block's own duration, an MP4 sample's),
/// except for MP3 in either container and AC-3 and E-AC-3 in MP4, whose durations come from
/// their frames' samples, even where the file stores the last frame shorter.
#[derive(Debug, Clone, Copy)]
enum Durations {
    Stored,
    /// The same for every frame, in the track's ticks.
    Fixed(i64),
    /// E-AC-3's, from each frame's header, at this many samples a second.
    Eac3(u32),
}

/// The samples in an E-AC-3 frame: 256 per audio block, as its header's `numblkscod` gives
/// them, or 6 blocks when `fscod` is 3 (ETSI TS 102 366, E.1.2.2).
fn eac3_samples(frame: &[u8]) -> Option<i64> {
    let byte = *frame.get(4)?;
    let blocks = match (byte >> 6, (byte >> 4) & 3) {
        (3, _) | (_, 3) => 6,
        (_, code) => i64::from(code) + 1,
    };
    Some(256 * blocks)
}

/// How many samples each of the stream's frames holds, where every frame holds the same:
/// AAC's 1,024, twice that with SBR, which doubles the rate; AC-3's 1,536; MP3's 1,152, or 576
/// below 32 kHz. E-AC-3's frames hold 256 to 1,536, and ffmpeg keeps their stored times.
fn samples_per_frame(stream: &Stream) -> Option<i64> {
    let Details::Audio(a) = &stream.details else {
        return None;
    };
    match stream.codec {
        Codec::Aac => match a.profile {
            Some(AudioProfile::HeAac | AudioProfile::HeAacV2) => Some(2048),
            Some(AudioProfile::AacLc) | None => Some(1024),
            Some(_) => None,
        },
        Codec::Ac3 => Some(1536),
        Codec::Mp3 => match a.sample_rate {
            Some(rate) if rate >= 32_000 => Some(1152),
            Some(_) => Some(576),
            None => None,
        },
        _ => None,
    }
}

/// The language the program map gives: the report's, or `und` where an MP4 track says so, as
/// ffmpeg writes it (`docs/observations/ts-writing.md`); the report leaves `und` out.
fn language(file: &File<'_>, id: u64, stream: &Stream) -> Option<[u8; 3]> {
    let reported = stream.language.as_deref().and_then(crate::fmp4::language);
    let File::Mp4(movie) = file else {
        return reported;
    };
    let und = movie
        .tracks
        .iter()
        .any(|t| u64::from(t.id) == id && t.language == pieria_mp4::Language::Iso639("und".into()));
    reported.or(und.then_some(*b"und"))
}

#[cfg(test)]
mod tests;
