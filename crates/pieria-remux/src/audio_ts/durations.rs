//! How long frames last for ffmpeg's list, as observed (`docs/observations/ts-audio-only.md`).
//! The last segment's length adds up its frames' durations: its first frame's is the codec's
//! frame in the track's ticks, rounded down, where the codec's frames all hold the same number
//! of samples; every other frame's is the duration ffmpeg's reading of the file gives it. That's
//! the file's own (a Matroska block's part, an MP4 sample's), except for MP3 in either
//! container and AC-3 and E-AC-3 in MP4, whose durations ffmpeg takes from their frames'
//! samples.

use pieria_probe::{AudioProfile, Codec, Details, Stream};

use crate::Packet;

/// A stream's frame durations, in the track's ticks.
#[derive(Debug, Clone, Copy)]
pub(super) struct Durations {
    /// The codec's frame, where its frames all hold the same.
    pub(super) frame: Option<i64>,
    /// Where the duration ffmpeg's reading of the file gives comes from.
    pub(super) given: Given,
}

/// Where the duration ffmpeg's reading of the file gives a frame comes from.
#[derive(Debug, Clone, Copy)]
pub(super) enum Given {
    /// The file's.
    Stored,
    /// The same for every frame.
    Fixed(i64),
    /// E-AC-3's, from the frame's headers, at this many samples a second.
    Eac3(u32),
}

impl Durations {
    /// For `stream`, whose track counts `timescale` ticks a second, read from MP4 or not.
    pub(super) fn new(stream: &Stream, timescale: u32, mp4: bool) -> Self {
        let rate = match &stream.details {
            Details::Audio(a) => a.sample_rate,
            _ => None,
        };
        let frame = samples_per_frame(stream);
        let frame = frame
            .zip(rate)
            .map(|(frame, rate)| ticks(frame, rate, timescale));
        let given = match (&stream.codec, frame, rate) {
            (Codec::Mp3, Some(ticks), _) => Given::Fixed(ticks),
            (Codec::Ac3, Some(ticks), _) if mp4 => Given::Fixed(ticks),
            (Codec::Eac3, _, Some(rate)) if mp4 => Given::Eac3(rate),
            _ => Given::Stored,
        };
        Self { frame, given }
    }

    /// How long `packet` lasts in the track's ticks: as a segment's first frame, and as any
    /// other.
    pub(super) fn of(&self, packet: &Packet, timescale: u32) -> (i64, i64) {
        let stored = || packet.duration.and_then(|d| i64::try_from(d).ok());
        let given = match self.given {
            Given::Stored => stored(),
            Given::Fixed(ticks) => Some(ticks),
            Given::Eac3(rate) => {
                eac3_samples(&packet.data).map_or_else(stored, |n| Some(ticks(n, rate, timescale)))
            }
        }
        .unwrap_or(0);
        (self.frame.unwrap_or(given), given)
    }
}

/// `samples` at `rate` a second, in ticks of a clock with `timescale` a second, rounded down.
fn ticks(samples: i64, rate: u32, timescale: u32) -> i64 {
    let wide = i128::from(samples) * i128::from(timescale) / i128::from(rate.max(1));
    i64::try_from(wide).unwrap_or(0)
}

/// The samples an MP4 sample of E-AC-3 holds: 256 per audio block, as each syncframe's
/// `numblkscod` gives them (6 blocks when `fscod` is 3), added up over the independent
/// substream 0's syncframes, as a sample may hold several (ETSI TS 102 366, E.1.2.2). None when
/// the sample doesn't start with a syncframe.
pub(super) fn eac3_samples(sample: &[u8]) -> Option<i64> {
    let mut rest = sample;
    let mut blocks = 0;
    while let [0x0B, 0x77, b2, b3, b4, ..] = *rest {
        let (stream_type, substream) = (b2 >> 6, (b2 >> 3) & 7);
        let words = (usize::from(b2 & 7) << 8 | usize::from(b3)) + 1;
        if stream_type != 1 && substream == 0 {
            blocks += match (b4 >> 6, (b4 >> 4) & 3) {
                (3, _) | (_, 3) => 6,
                (_, code) => i64::from(code) + 1,
            };
        }
        rest = rest.get(words * 2..)?;
        if rest.is_empty() {
            break;
        }
    }
    (blocks > 0).then_some(256 * blocks)
}

/// How many samples each of the stream's frames holds, where every frame holds the same:
/// AAC's 1,024, twice that with SBR, which doubles the rate; AC-3's 1,536; MP3's 1,152, or 576
/// below 32 kHz. E-AC-3's frames hold 256 to 1,536, and ffmpeg keeps their stored times.
pub(crate) fn samples_per_frame(stream: &Stream) -> Option<i64> {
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
