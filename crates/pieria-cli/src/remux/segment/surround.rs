//! Decode only the requested audio window, fold the bed to stereo and encode raw
//! AAC LC. Absolute AAC boundaries make adjacent requests agree even after seeks.

use super::*;
use crate::convert::mixing::Mixing;
use pieria_aac::encoder::{DELAY, Encoder, Rate, Settings};
use pieria_audio::Audio;
use pieria_core::audio::FloatBlock;
use pieria_downmix::{Layout, Levels};
use pieria_probe::Codec;
use pieria_remux::Frame;

const RATE: u32 = 48_000;
const FRAME: i64 = 1024;
const SECOND: i64 = 1_000_000_000;
const MAX_WINDOW: i64 = 15 * SECOND;

fn unsupported_audio() -> Error {
    Error::Unsupported {
        at: 0,
        what: "missing, damaged or unsupported surround audio for host AAC",
    }
}

pub(super) fn selection(request: &Request, report: &Report) -> Result<Option<usize>, Failure> {
    if !request.aac {
        return Ok(None);
    }
    let stream = request
        .audio
        .and_then(|i| report.streams.get(i))
        .ok_or_else(|| failure(unsupported_audio()))?;
    // MP4 may leave the channel bed to the TrueHD major sync. The
    // decoder must still supply a supported layout on every block.
    let mp4 = matches!(report.container, Container::Mp4 | Container::QuickTime);
    if !matches!(stream.codec, Codec::TrueHd)
        || !matches!(&stream.details, Details::Audio(a)
            if a.sample_rate == Some(RATE)
                && (matches!(a.channels, Some(1..=8)) || (mp4 && a.channels.is_none())))
    {
        return Err(failure(unsupported_audio()));
    }
    Ok(request.audio)
}

fn boundary(ns: i64) -> i64 {
    let divisor = i128::from(SECOND) * i128::from(FRAME);
    let frames = (i128::from(ns.max(0)) * i128::from(RATE) + divisor - 1) / divisor;
    frames as i64 * FRAME
}

pub(super) fn render(
    source: &(impl Source + Sync),
    stream: usize,
    limits: &Limits,
    request: &Request,
    duration_ns: Option<u64>,
) -> Result<Vec<Frame>, Error> {
    let from = request.start.unwrap_or(0).max(0);
    let to = request
        .end
        .or_else(|| duration_ns.and_then(|v| i64::try_from(v).ok()))
        .ok_or_else(invalid)?;
    let mut window = Window::new(from, to)?;
    let seek = (window.begin * 1000 / i64::from(RATE)) as u64 * 1_000_000;
    let mut mixer = Mixing::new(Layout::Stereo, Levels::DEFAULT);
    let mut layout = None;
    let mut left = 30 * RATE as usize;
    let decoded = pieria_audio::each_block_from(
        source,
        Some(stream),
        limits,
        seek,
        |_| {},
        |audio, speakers, at| {
            left = left.checked_sub(audio.len()).ok_or_else(large)?;
            let (rate, channels) = match audio {
                Audio::Int(b) => (b.sample_rate, b.channels),
                Audio::Float(b) => (b.sample_rate, b.channels),
            };
            if rate != RATE
                || !(1..=8).contains(&channels)
                || speakers.len() != usize::from(channels)
                || layout.get_or_insert_with(|| speakers.to_vec()) != speakers
            {
                return Err(unsupported_audio());
            }
            let mixed = if channels > 2 {
                Some(
                    mixer
                        .apply(audio, speakers)
                        .map_err(|_| unsupported_audio())?
                        .ok_or_else(unsupported_audio)?
                        .0,
                )
            } else {
                None
            };
            window.add(mixed.as_ref().unwrap_or(audio), at)
        },
    )?;
    if decoded.damaged > 0 || !matches!(decoded.codec, Codec::TrueHd) {
        return Err(unsupported_audio());
    }
    window.encode(limits, request.end.is_none())
}

struct Window {
    begin: i64,
    first: i64,
    end: i64,
    next: i64,
    len: usize,
    samples: Vec<f32>,
}

impl Window {
    fn new(from: i64, to: i64) -> Result<Self, Error> {
        if from < 0 || to <= from || to - from > MAX_WINDOW {
            return Err(invalid());
        }
        let (first, end) = (boundary(from), boundary(to));
        if first >= end {
            return Err(invalid());
        }
        // Warm up the transform before the first wanted frame and let it see
        // the following frame past a cut. At EOF the short tail stays zero.
        let begin = (first - 4 * FRAME).max(0);
        let len = usize::try_from(end + FRAME - begin).map_err(|_| large())?;
        Ok(Self {
            begin,
            first,
            end,
            next: begin,
            len,
            samples: vec![0.0; len * 2],
        })
    }

    fn add(&mut self, audio: &Audio<'_>, at: i64) -> Result<ControlFlow<()>, Error> {
        let stop = self.end + FRAME;
        let end = at.saturating_add(audio.len() as i64).min(stop);
        let start = self.next.max(at);
        if end > start {
            // Allow short track offsets at the start, and millisecond timecode
            // rounding inside a Matroska file, but never mask missing sections.
            let tolerance = if self.next == self.begin && self.first == 0 {
                12_000
            } else {
                96
            };
            if start - self.next > tolerance {
                return Err(unsupported_audio());
            }
            let count = (end - start) as usize;
            let skip = (start - at) as usize;
            for channel in 0..2 {
                let offset = channel * self.len + (start - self.begin) as usize;
                let out = self
                    .samples
                    .get_mut(offset..offset + count)
                    .ok_or_else(invalid)?;
                match audio {
                    Audio::Float(b) => {
                        let samples = b
                            .channel(channel.min(usize::from(b.channels - 1)))
                            .and_then(|s| s.get(skip..skip + count))
                            .ok_or_else(invalid)?;
                        out.copy_from_slice(samples);
                    }
                    Audio::Int(b) => {
                        let samples = b
                            .channel_f32(channel.min(usize::from(b.channels - 1)))
                            .ok_or_else(invalid)?;
                        for (dst, sample) in out.iter_mut().zip(samples.skip(skip)) {
                            *dst = sample;
                        }
                    }
                }
            }
            self.next = end;
        }
        Ok(if self.next == stop || at >= stop {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }

    fn encode(self, limits: &Limits, terminal: bool) -> Result<Vec<Frame>, Error> {
        // A final track offset is possible. A missing tail in the middle
        // of playback must never turn into a successful silent cut.
        let pad = if terminal { 12_000 } else { 0 };
        if self.next <= self.first || self.next < self.end - pad {
            return Err(unsupported_audio());
        }
        let mut settings = Settings::new(RATE, 2);
        settings.rate = Rate::Average(192_000);
        let mut encoder =
            Encoder::new(settings, limits)?.numbered_from((self.begin / FRAME) as u64);
        let mut frames = Vec::new();
        let mut pts = self.begin - DELAY as i64;
        let mut push = |data: &[u8]| {
            if (self.first..self.end).contains(&pts) {
                frames.push(Frame {
                    pts,
                    dts: pts,
                    duration: FRAME as u64,
                    keyframe: true,
                    data: data.to_vec(),
                });
            }
            pts += FRAME;
            Ok(())
        };
        encoder.push(
            &FloatBlock {
                sample_rate: RATE,
                channels: 2,
                len: self.len,
                samples: &self.samples,
            },
            &mut push,
        )?;
        encoder.finish(push)?;
        if frames.len() as i64 * FRAME != self.end - self.first {
            return Err(invalid());
        }
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp4_can_declare_the_channel_bed_in_the_truehd_frames() {
        let source = include_bytes!("../../../../pieria-audio/tests/files/truehd.mp4").to_vec();
        let limits = Limits::default();
        let mut report = pieria_probe::probe(&source, &limits).unwrap();
        let request = parse(
            "segment-source".as_ref(),
            &["1".into(), "aac:0".into(), "first".into(), "end".into()],
        )
        .unwrap();
        let Details::Audio(a) = &mut report.streams[0].details else {
            unreachable!()
        };
        a.channels = None;
        assert!(matches!(selection(&request, &report), Ok(Some(0))));
        let frames = render(&source, 0, &limits, &request, report.duration_ns).unwrap();
        assert_eq!(frames.len(), 24);
        let Details::Audio(a) = &mut report.streams[0].details else {
            unreachable!()
        };
        a.channels = Some(9);
        assert!(selection(&request, &report).is_err());
    }

    #[test]
    fn intervals_share_an_absolute_clock_and_never_emit_warmup() {
        let mut previous = 0;
        for (from, to) in [(0, 67_000_000), (67_000_000, 144_000_000)] {
            let mut w = Window::new(from, to).unwrap();
            let samples = vec![0.1; w.len];
            let mono = Audio::Float(FloatBlock {
                sample_rate: RATE,
                channels: 1,
                len: w.len,
                samples: &samples,
            });
            assert!(w.add(&mono, w.begin).unwrap().is_break());
            let frames = w.encode(&Limits::default(), false).unwrap();
            assert_eq!(frames.first().unwrap().pts, previous);
            previous = frames.last().unwrap().pts + FRAME;
            assert_eq!(previous, boundary(to));
        }
    }

    #[test]
    fn a_short_track_cannot_replace_missing_audio_in_an_intermediate_cut() {
        let mut window = Window::new(0, SECOND).unwrap();
        let samples = vec![0.1; RATE as usize - 1000];
        let audio = Audio::Float(FloatBlock {
            sample_rate: RATE,
            channels: 1,
            len: samples.len(),
            samples: &samples,
        });
        assert!(window.add(&audio, 0).unwrap().is_continue());
        assert!(window.encode(&Limits::default(), false).is_err());
        let mut gap = Window::new(0, SECOND).unwrap();
        assert!(gap.add(&audio, 12_001).is_err());
    }

    #[test]
    fn refuse_invalid_or_empty_windows() {
        assert!(Window::new(0, MAX_WINDOW + 1).is_err());
        assert!(Window::new(1, 2).is_err());
        assert!(Window::new(-1, i64::MAX).is_err());
        let w = Window::new(0, SECOND).unwrap();
        assert!(w.encode(&Limits::default(), false).is_err());
    }
}
