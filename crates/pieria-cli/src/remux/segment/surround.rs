//! Decode only the requested audio window, select the bed and encode raw
//! AAC LC. Absolute AAC boundaries make adjacent requests agree even after seeks.

mod high_rate;

use super::sound::Sound;
use super::*;
use crate::convert::mixing::Mixing;
use pieria_aac::encoder::{DELAY, Encoder, Rate, Settings};
use pieria_audio::Audio;
use pieria_core::audio::FloatBlock;
use pieria_downmix::{Layout, Levels};
use pieria_probe::{AudioProfile, Codec};
use pieria_remux::Frame;

// The normal stereo conversion agreed with the host. The mixer scales
// all gains together to keep the loudest possible sum within full scale.
const HOST_LEVELS: Levels = Levels {
    centre: 1.0,
    surround: 0.707,
    lfe: 0.316,
};
const RATE: u32 = 48_000;
const FRAME: i64 = 1024;
/// Samples encoded past a cut. The last frame's window shape follows from the attacks up to
/// two frames on, whose last run ends 2,624 samples past the cut. Any less, and a loud sound
/// broken off there reads as an attack itself (or one after it is missed), the shape doesn't
/// match the next cut's first frame, and the overlap between the two doesn't cancel: a click.
const LOOKAHEAD: i64 = 3 * FRAME;
const SECOND: i64 = 1_000_000_000;
const MAX_WINDOW: i64 = 15 * SECOND;
/// Samples a time in milliseconds may be off by, rounded twice.
const ROUNDING: i64 = 96;

fn unsupported_audio() -> Error {
    Error::Unsupported {
        at: 0,
        what: "missing, damaged or unsupported surround audio for host AAC",
    }
}

// The requested input speakers can differ from every available AAC output.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Bed {
    Front,
    Quad,
    Matching(HostAac),
}

impl Bed {
    pub(super) fn parse(selector: &str) -> Option<Self> {
        match selector {
            "aac-mix30" => Some(Self::Front),
            "aac-mixquad" => Some(Self::Quad),
            "aac-mix51" => Some(Self::Matching(HostAac::Surround51)),
            "aac-mix71" => Some(Self::Matching(HostAac::Surround71)),
            _ => None,
        }
    }

    fn positions(self) -> &'static [u32] {
        use pieria_probe::speakers::{C, L, LS, R, RS};
        match self {
            Self::Front => &[L, R, C],
            Self::Quad => &[L, R, LS, RS],
            Self::Matching(_) => &[],
        }
    }

    fn accepts(self, a: &pieria_probe::Audio) -> bool {
        match self {
            Self::Matching(HostAac::Surround71) => seven_one(a),
            Self::Matching(layout) => {
                a.channels == Some(u32::from(layout.channels()))
                    && a.speakers == pieria_probe::speakers::from_aac(layout.channels())
            }
            _ => {
                let expected = self.positions();
                a.channels == Some(expected.len() as u32)
                    && a.speakers == Some(expected.iter().fold(0, |mask, s| mask | s))
            }
        }
    }

    fn decoded(self, speakers: &[u32]) -> bool {
        match self {
            Self::Matching(HostAac::Stereo) => {
                speakers == [pieria_probe::speakers::L, pieria_probe::speakers::R]
            }
            Self::Matching(layout) => speakers.len() == usize::from(layout.channels()),
            _ => {
                let expected = self.positions();
                speakers.len() == expected.len() && expected.iter().all(|s| speakers.contains(s))
            }
        }
    }
}

pub(super) fn selection(request: &Request, report: &Report) -> Result<Option<usize>, Failure> {
    let Some(output) = request.aac else {
        return Ok(None);
    };
    let stream = request
        .audio
        .and_then(|i| report.streams.get(i))
        .ok_or_else(|| failure(unsupported_audio()))?;
    // MP4 may leave the channel bed to the TrueHD major sync. The
    // decoder must still supply a supported layout on every block.
    let mp4 = matches!(report.container, Container::Mp4 | Container::QuickTime);
    let Details::Audio(a) = &stream.details else {
        return Err(failure(unsupported_audio()));
    };
    let bed = request.mix_from.unwrap_or(Bed::Matching(output));
    if request.mix_from.is_some() && (!matches!(a.bit_depth, Some(16 | 24)) || !bed.accepts(a)) {
        return Err(failure(unsupported_audio()));
    }
    let compatible = match stream.codec {
        Codec::TrueHd => match bed {
            Bed::Front | Bed::Quad => false,
            Bed::Matching(HostAac::Stereo) => {
                matches!(a.channels, Some(1..=8)) || (mp4 && a.channels.is_none())
            }
            Bed::Matching(HostAac::Surround51) => a.channels == Some(6) && a.atmos == Some(false),
            Bed::Matching(HostAac::Surround71) => a.atmos == Some(false) && seven_one(a),
        },
        // The channel count alone cannot distinguish a normal surround bed
        // from a height pair. Leave DTS:X and uncertain layouts to the caller.
        Codec::Dts => {
            a.profile == Some(AudioProfile::DtsHdMa)
                && a.dts_x == Some(false)
                && matches!(a.bit_depth, Some(16 | 24))
                && bed.accepts(a)
        }
        _ => false,
    };
    if !compatible || !high_rate::accepts(a, &stream.codec, bed) {
        return Err(failure(unsupported_audio()));
    }
    Ok(request.audio)
}

// Some streams call their side pair surrounds. Only accept those
// positions as sides in the presence of an explicit rear pair.
fn seven_one(a: &pieria_probe::Audio) -> bool {
    a.channels == Some(8)
        && matches!(a.bit_depth, Some(16 | 24))
        && a.speakers.is_some_and(|s| positions(s).is_some())
}

fn positions(mask: u32) -> Option<[u32; 8]> {
    use pieria_probe::speakers::{C, L, LFE1, LS, LSR, LSS, R, RS, RSR, RSS};
    [
        [C, L, R, LSS, RSS, LSR, RSR, LFE1],
        [C, L, R, LS, RS, LSR, RSR, LFE1],
    ]
    .into_iter()
    .find(|bed| bed.iter().fold(0, |m, s| m | s) == mask)
}

fn seven_order(speakers: &[u32]) -> Result<[usize; 8], Error> {
    let mut order = [0; 8];
    if speakers.len() != order.len() {
        return Err(unsupported_audio());
    }
    let expected =
        positions(speakers.iter().fold(0, |m, s| m | s)).ok_or_else(unsupported_audio)?;
    for (plane, speaker) in order.iter_mut().zip(expected) {
        *plane = speakers
            .iter()
            .position(|&s| s == speaker)
            .ok_or_else(unsupported_audio)?;
    }
    Ok(order)
}

fn boundary(ns: i64) -> i64 {
    let divisor = i128::from(SECOND) * i128::from(FRAME);
    let frames = (i128::from(ns.max(0)) * i128::from(RATE) + divisor - 1) / divisor;
    frames as i64 * FRAME
}

fn samples(ns: i64) -> i64 {
    (i128::from(ns) * i128::from(RATE) / i128::from(SECOND)) as i64
}

pub(super) fn render(
    source: &(impl Source + Sync),
    stream: usize,
    selected: &pieria_probe::Stream,
    limits: &Limits,
    request: &Request,
    end_ns: Option<u64>,
    around: impl FnOnce(i64) -> Result<Sound, Error>,
) -> Result<Vec<Frame>, Error> {
    let codec = &selected.codec;
    let input = high_rate::rate(selected)?;
    let mut high = high_rate::Convert::default();
    let from = request.start.unwrap_or(0).max(0);
    let to = request
        .end
        .or_else(|| end_ns.and_then(|v| i64::try_from(v).ok()))
        .ok_or_else(invalid)?;
    let output = request.aac.ok_or_else(unsupported_audio)?;
    let bed = request.mix_from.unwrap_or(Bed::Matching(output));
    let mut window = Window::new(from, to, output, limits)?;
    let needed = window.end + LOOKAHEAD;
    let sound = around(needed.saturating_mul(SECOND) / i64::from(RATE))?;
    window.start = samples(sound.start);
    let last = sound.last.map(samples);
    if window.start >= needed || last.is_some_and(|at| at <= window.begin) {
        window.next = needed;
        return window.encode(false);
    }
    let seek = (window.begin * 1000 / i64::from(RATE)) as u64 * 1_000_000;
    let levels = if request.mix_from.is_some() {
        HOST_LEVELS
    } else {
        Levels::DEFAULT
    };
    let mut mixer = Mixing::new(Layout::Stereo, levels);
    let mut layout = None;
    let factor = i64::from(input / RATE);
    let mut left = 30 * input as usize;
    let decoded = pieria_audio::each_block_from(
        source,
        Some(stream),
        limits,
        seek,
        |_| {},
        |audio, speakers, at| {
            left = left.checked_sub(audio.len()).ok_or_else(large)?;
            // Both lossless decoders supply integers. A floating-point
            // block would indicate a switch to the lossy DTS core.
            let Audio::Int(block) = audio else {
                return Err(unsupported_audio());
            };
            let (rate, channels) = (block.sample_rate, block.channels);
            if (*codec == Codec::Dts || input != RATE) && !bed.decoded(speakers) {
                return Err(unsupported_audio());
            }
            if rate != input
                || !(1..=8).contains(&channels)
                || speakers.len() != usize::from(channels)
                || layout.get_or_insert_with(|| speakers.to_vec()) != speakers
            {
                return Err(unsupported_audio());
            }

            // Past the track's last packet the decoder would read on to the end of the file.
            let more = |flow| match last {
                Some(last) if at / factor >= last - ROUNDING => ControlFlow::Break(()),
                _ => flow,
            };
            // Validate the decoded positions even for stereo output. Mixing uses
            // the original speaker order to find the weight of each plane.
            if bed == Bed::Matching(HostAac::Surround71) {
                let order = seven_order(speakers)?;
                if request.mix_from.is_none() {
                    return high.push(&mut window, audio, at, &order, limits).map(more);
                }
            }
            if bed == Bed::Matching(HostAac::Surround51) {
                let order = surround_order(speakers)?;
                if request.mix_from.is_none() {
                    return high.push(&mut window, audio, at, &order, limits).map(more);
                }
            }
            if high_rate::preroll(&window, at, audio.len(), factor) {
                return Ok(ControlFlow::Continue(()));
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
            high.push(
                &mut window,
                mixed.as_ref().unwrap_or(audio),
                at,
                &[0, usize::from(channels > 1)],
                limits,
            )
            .map(more)
        },
    )?;
    if decoded.damaged > 0 || decoded.codec != *codec {
        return Err(unsupported_audio());
    }
    high.finish(&mut window)?;
    // The sound is over, not missing: what's left of the cut stays silent.
    if last.is_some_and(|at| window.next >= at - ROUNDING) {
        window.next = needed;
    }
    window.encode(request.end.is_none())
}

// A channel count alone cannot distinguish the intended bed from a height
// pair, an extra centre or a second LFE. AAC configuration 6 codes centre first.
fn surround_order(speakers: &[u32]) -> Result<[usize; 6], Error> {
    use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};
    let mut order = [0; 6];
    if speakers.len() != order.len() {
        return Err(unsupported_audio());
    }
    for (plane, speaker) in order.iter_mut().zip([C, L, R, LS, RS, LFE1]) {
        *plane = speakers
            .iter()
            .position(|&s| s == speaker)
            .ok_or_else(unsupported_audio)?;
    }
    Ok(order)
}

struct Window {
    output: HostAac,
    /// Where the track's sound starts: silence before it isn't a gap.
    start: i64,
    begin: i64,
    first: i64,
    end: i64,
    next: i64,
    len: usize,
    samples: Vec<f32>,
    base: i64,
    encoder: Encoder,
    encoded: Encoded,
}

struct Encoded {
    first: i64,
    end: i64,
    pts: i64,
    frames: Vec<Frame>,
}

impl Encoded {
    fn add(&mut self, data: &[u8]) -> Result<(), Error> {
        if (self.first..self.end).contains(&self.pts) {
            self.frames.push(Frame {
                pts: self.pts,
                dts: self.pts,
                duration: FRAME as u64,
                keyframe: true,
                data: data.to_vec(),
            });
        }
        self.pts += FRAME;
        Ok(())
    }
}

impl Window {
    fn new(from: i64, to: i64, output: HostAac, limits: &Limits) -> Result<Self, Error> {
        if from < 0 || to <= from || to - from > MAX_WINDOW {
            return Err(invalid());
        }
        let (first, end) = (boundary(from), boundary(to));
        if first >= end {
            return Err(invalid());
        }
        // Warm up the transform before the first wanted frame and let it see
        // the following frames past a cut. At EOF the short tail stays zero.
        let begin = (first - 4 * FRAME).max(0);
        // Stage at most eight frames of planar samples. The encoder keeps
        // its own transform history and never sees a gap between batches.
        let len = usize::try_from((end + LOOKAHEAD - begin).min(8 * FRAME)).map_err(|_| large())?;
        let mut settings = Settings::new(RATE, output.channels());
        settings.rate = Rate::Average(match output {
            HostAac::Stereo => 192_000,
            HostAac::Surround51 => 384_000,
            HostAac::Surround71 => 512_000,
        });
        let encoder = Encoder::new(settings, limits)?.numbered_from((begin / FRAME) as u64);
        Ok(Self {
            output,
            start: 0,
            begin,
            first,
            end,
            next: begin,
            len,
            samples: vec![0.0; len * usize::from(output.channels())],
            base: begin,
            encoder,
            encoded: Encoded {
                first,
                end,
                pts: begin - DELAY as i64,
                frames: Vec::new(),
            },
        })
    }

    fn add(
        &mut self,
        audio: &Audio<'_>,
        at: i64,
        order: &[usize],
    ) -> Result<ControlFlow<()>, Error> {
        if order.len() != usize::from(self.output.channels()) {
            return Err(unsupported_audio());
        }
        let stop = self.end + LOOKAHEAD;
        let end = at.saturating_add(audio.len() as i64).min(stop);
        let start = self.next.max(at);
        if end > start {
            // Allow short track offsets at the start, and millisecond timecode
            // rounding inside a Matroska file, but never mask missing sections.
            let tolerance = if self.next == self.begin && self.first == 0 {
                12_000
            } else {
                ROUNDING
            };
            if start - self.next.max(self.start) > tolerance {
                return Err(unsupported_audio());
            }
            let mut start = start;
            while start < end {
                let edge = self.base + self.len as i64;
                if start >= edge {
                    self.flush()?;
                    continue;
                }
                let count = (end.min(edge) - start) as usize;
                let skip = (start - at) as usize;
                for (channel, &plane) in order.iter().enumerate() {
                    let offset = channel * self.len + (start - self.base) as usize;
                    let out = self
                        .samples
                        .get_mut(offset..offset + count)
                        .ok_or_else(invalid)?;
                    match audio {
                        Audio::Float(b) => {
                            let samples = b
                                .channel(plane)
                                .and_then(|s| s.get(skip..skip + count))
                                .ok_or_else(invalid)?;
                            out.copy_from_slice(samples);
                        }
                        Audio::Int(b) => {
                            let samples = b.channel_f32(plane).ok_or_else(invalid)?;
                            for (dst, sample) in out.iter_mut().zip(samples.skip(skip)) {
                                *dst = sample;
                            }
                        }
                    }
                }
                start += count as i64;
            }
            self.next = end;
        }
        Ok(if self.next == stop || at >= stop {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }

    fn flush(&mut self) -> Result<(), Error> {
        self.encoder.push(
            &FloatBlock {
                sample_rate: RATE,
                channels: self.output.channels(),
                len: self.len,
                samples: &self.samples,
            },
            |data| self.encoded.add(data),
        )?;
        self.base += self.len as i64;
        let left = usize::try_from(self.end + LOOKAHEAD - self.base).map_err(|_| invalid())?;
        self.len = self.len.min(left);
        self.samples.fill(0.);
        Ok(())
    }

    fn encode(mut self, terminal: bool) -> Result<Vec<Frame>, Error> {
        // A final track offset is possible. A missing tail in the middle
        // of playback must never turn into a successful silent cut.
        let pad = if terminal { 12_000 } else { 0 };
        if self.next <= self.first || self.next < self.end - pad {
            return Err(unsupported_audio());
        }
        while self.len != 0 {
            self.flush()?;
        }
        self.encoder.finish(|data| self.encoded.add(data))?;
        if self.encoded.frames.len() as i64 * FRAME != self.end - self.first {
            return Err(invalid());
        }
        Ok(self.encoded.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_one_accepts_only_an_explicit_side_and_rear_bed() {
        use pieria_probe::speakers::{C, L, LFE1, LH, LS, LSR, LSS, R, RH, RS, RSR, RSS};
        for pair in [[LS, RS], [LSS, RSS]] {
            let speakers = [L, R, C, LFE1, LSR, RSR, pair[0], pair[1]];
            assert_eq!(seven_order(&speakers).unwrap(), [2, 0, 1, 6, 7, 4, 5, 3]);
        }
        for bad in [
            &[L, R, C, LFE1, LS, RS][..],
            &[L, R, C, LFE1, LSS, RSS, LS, RS],
            &[L, R, C, LFE1, LSS, RSS, LSR, LSR],
            &[L, R, C, LFE1, LH, RH, LSR, RSR],
            &[L, R, C, LFE1, LS, RSS, LSR, RSR],
        ] {
            assert!(seven_order(bad).is_err());
        }
    }

    #[test]
    fn seven_one_requires_fragments_and_a_plain_lossless_track() {
        let source = include_bytes!("../../../../pieria-dts/tests/files/xll-71.dtshd").as_slice();
        let report = pieria_probe::probe(source, &Limits::default()).unwrap();
        let request = parse("init-source".as_ref(), &["1".into(), "aac71:0".into()]).unwrap();
        assert!(matches!(selection(&request, &report), Ok(Some(0))));
        assert!(
            parse(
                "segment-source".as_ref(),
                &["1".into(), "aac71:0".into(), "first".into(), "end".into()]
            )
            .is_none()
        );
        assert_eq!(HostAac::Surround71.channels(), 8);
        for codec in [Codec::Dts, Codec::TrueHd] {
            let mut plain = report.clone();
            plain.streams[0].codec = codec.clone();
            let Details::Audio(a) = &mut plain.streams[0].details else {
                unreachable!()
            };
            if codec == Codec::TrueHd {
                a.profile = None;
            }
            assert!(selection(&request, &plain).is_ok());
            let reject = |change: fn(&mut pieria_probe::Audio)| {
                let mut copy = plain.clone();
                let Details::Audio(a) = &mut copy.streams[0].details else {
                    unreachable!()
                };
                change(a);
                assert!(selection(&request, &copy).is_err());
            };
            reject(|a| a.speakers = None);
            reject(|a| a.speakers = Some(393279));
            reject(|a| a.channels = Some(6));
            reject(|a| a.bit_depth = None);
            reject(|a| a.sample_rate = Some(96000));
            reject(|a| {
                a.atmos = Some(true);
                a.dts_x = Some(true);
            });
            reject(|a| {
                a.atmos = None;
                a.dts_x = None;
            });
        }
        let request = parse(
            "fragment-source".as_ref(),
            &[
                "1".into(),
                "aac71:0".into(),
                "first".into(),
                "end".into(),
                "1".into(),
            ],
        )
        .unwrap();
        let frames = render(
            &source.to_vec(),
            0,
            &report.streams[0],
            &Limits::default(),
            &request,
            Some(40_000_000),
            |_| Ok(Sound::default()),
        )
        .unwrap();
        assert_eq!(frames.len(), 2);
        assert!(frames.iter().all(|f| !f.data.is_empty()));
    }

    #[test]
    fn master_audio_needs_a_known_plain_bed_and_matching_output() {
        let source =
            include_bytes!("../../../../pieria-dts/tests/files/xll-prediction.dtshd").as_slice();
        let report = pieria_probe::probe(source, &Limits::default()).unwrap();
        let request = parse("init-source".as_ref(), &["1".into(), "aac51:0".into()]).unwrap();
        let stereo = parse("init-source".as_ref(), &["1".into(), "aac:0".into()]).unwrap();
        assert!(matches!(selection(&request, &report), Ok(Some(0))));
        assert!(selection(&stereo, &report).is_err());
        let reject = |change: fn(&mut pieria_probe::Audio)| {
            let mut copy = report.clone();
            let Details::Audio(a) = &mut copy.streams[0].details else {
                unreachable!()
            };
            change(a);
            assert!(selection(&request, &copy).is_err());
        };
        reject(|a| a.profile = Some(AudioProfile::DtsHdHra));
        reject(|a| a.profile = Some(AudioProfile::Dts));
        reject(|a| a.dts_x = Some(true));
        reject(|a| a.dts_x = None);
        reject(|a| a.channels = Some(8));
        reject(|a| a.speakers = None);
        reject(|a| a.speakers = Some(1959));
        reject(|a| a.sample_rate = Some(88_200));
        reject(|a| a.bit_depth = None);

        let source =
            include_bytes!("../../../../pieria-dts/tests/files/xll-stereo.dtshd").as_slice();
        let report = pieria_probe::probe(source, &Limits::default()).unwrap();
        assert!(matches!(selection(&stereo, &report), Ok(Some(0))));
        assert!(selection(&request, &report).is_err());
    }

    #[test]
    fn smaller_dts_beds_require_the_right_speakers_at_probe_and_decode() {
        use pieria_probe::speakers::{C, L, LFE1, LS, LSR, R, RS, RSR};
        let front =
            include_bytes!("../../../../pieria-dts/tests/files/xll-common.dtshd").as_slice();
        let quad = include_bytes!("../../../../pieria-dts/tests/files/xll-16bit.dtshd").as_slice();
        for (source, kind, good, wrong) in [
            (front, "aac-mix30:0", &[C, L, R][..], &[L, R, LFE1][..]),
            (quad, "aac-mixquad:0", &[L, R, LS, RS], &[L, R, LSR, RSR]),
        ] {
            let mut report = pieria_probe::probe(source, &Limits::default()).unwrap();
            let parse_audio =
                |arg: &str| parse("init-source".as_ref(), &["1".into(), arg.into()]).unwrap();
            let request = parse_audio(kind);
            assert!(matches!(selection(&request, &report), Ok(Some(0))));
            assert_eq!(request.aac.unwrap().channels(), 2);
            assert!(selection(&parse_audio("aac:0"), &report).is_err());
            let bed = request.mix_from.unwrap();
            assert!(bed.decoded(good));
            assert!(!bed.decoded(wrong));
            let mut duplicate = good.to_vec();
            duplicate[0] = duplicate[1];
            assert!(!bed.decoded(&duplicate));
            let Details::Audio(a) = &mut report.streams[0].details else {
                unreachable!()
            };
            a.speakers = Some(wrong.iter().fold(0, |mask, s| mask | s));
            assert!(selection(&request, &report).is_err());
        }
    }

    #[test]
    fn master_audio_decodes_the_requested_lossless_beds() {
        for (source, choice) in [
            (
                include_bytes!("../../../../pieria-dts/tests/files/xll-common.dtshd").as_slice(),
                "aac-mix30:0",
            ),
            (
                include_bytes!("../../../../pieria-dts/tests/files/xll-16bit.dtshd").as_slice(),
                "aac-mixquad:0",
            ),
            (
                include_bytes!("../../../../pieria-dts/tests/files/xll-prediction.dtshd")
                    .as_slice(),
                "aac51:0",
            ),
            (
                include_bytes!("../../../../pieria-dts/tests/files/xll-stereo.dtshd").as_slice(),
                "aac:0",
            ),
        ] {
            let limits = Limits::default();
            let request = parse(
                "segment-source".as_ref(),
                &["1".into(), choice.into(), "first".into(), "end".into()],
            )
            .unwrap();
            let frames = render(
                &source.to_vec(),
                0,
                &pieria_probe::probe(source, &limits).unwrap().streams[0],
                &limits,
                &request,
                Some(20_000_000),
                |_| Ok(Sound::default()),
            )
            .unwrap();
            assert_eq!(frames.len(), 1);
            assert!(!frames[0].data.is_empty());
        }
    }

    #[test]
    fn aac51_requires_a_plain_bed_and_preserves_each_plane() {
        use pieria_probe::speakers::{C, L, LFE1, LH, LS, R, RH, RS};
        let order = surround_order(&[L, R, C, LFE1, LS, RS]).unwrap();
        assert_eq!(order, [2, 0, 1, 4, 5, 3]);
        for unsupported in [
            &[L, R][..],
            &[L, R, C, LFE1, LH, RH],
            &[L, R, C, LS, LS, RS],
            &[L, R, C, LFE1, LS, RS, LH, RH],
        ] {
            assert!(surround_order(unsupported).is_err());
        }
        let mut window = Window::new(0, SECOND, HostAac::Surround51, &Limits::default()).unwrap();
        let samples = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        let block = Audio::Float(FloatBlock {
            sample_rate: RATE,
            channels: 6,
            len: 1,
            samples: &samples,
        });
        assert!(window.add(&block, 0, &order).unwrap().is_continue());
        let planes: Vec<_> = window.samples.iter().step_by(window.len).copied().collect();
        assert_eq!(planes, [0.3, 0.1, 0.2, 0.5, 0.6, 0.4]);
    }

    #[test]
    fn stereo_mix_rejects_unknown_layout_depth_and_object_extensions() {
        let five =
            include_bytes!("../../../../pieria-headers/tests/files/truehd-5.1.mkv").as_slice();
        let seven = include_bytes!("../../../../pieria-dts/tests/files/xll-71.dtshd").as_slice();
        for (source, arg) in [(five, "aac-mix51:0"), (seven, "aac-mix71:0")] {
            let report = pieria_probe::probe(source, &Limits::default()).unwrap();
            let request = parse("init-source".as_ref(), &["1".into(), arg.into()]).unwrap();
            assert!(matches!(selection(&request, &report), Ok(Some(0))));
            let reject = |change: fn(&mut pieria_probe::Audio)| {
                let mut copy = report.clone();
                let Details::Audio(a) = &mut copy.streams[0].details else {
                    unreachable!()
                };
                change(a);
                assert!(selection(&request, &copy).is_err());
            };
            reject(|a| a.speakers = None);
            reject(|a| a.bit_depth = None);
            reject(|a| a.sample_rate = Some(88_200));
            reject(|a| {
                a.dts_x = Some(true);
                a.atmos = Some(true);
            });
            reject(|a| {
                a.dts_x = None;
                a.atmos = None;
            });
        }
    }

    #[test]
    fn aac51_rejects_uncertain_or_object_audio_before_writing_a_map() {
        let source =
            include_bytes!("../../../../pieria-headers/tests/files/truehd-5.1.mkv").as_slice();
        let mut report = pieria_probe::probe(source, &Limits::default()).unwrap();
        let request = parse("init-source".as_ref(), &["1".into(), "aac51:0".into()]).unwrap();
        assert!(matches!(selection(&request, &report), Ok(Some(0))));
        for (channels, atmos) in [
            (None, Some(false)),
            (Some(2), Some(false)),
            (Some(8), Some(false)),
            (Some(6), Some(true)),
            (Some(6), None),
        ] {
            let Details::Audio(a) = &mut report.streams[0].details else {
                unreachable!()
            };
            a.channels = channels;
            a.atmos = atmos;
            assert!(selection(&request, &report).is_err());
        }
    }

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
        let frames = render(
            &source,
            0,
            &report.streams[0],
            &limits,
            &request,
            report.duration_ns,
            |_| Ok(Sound::default()),
        )
        .unwrap();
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
            let mut w = Window::new(from, to, HostAac::Stereo, &Limits::default()).unwrap();
            let samples = vec![0.1; (w.end + LOOKAHEAD - w.begin) as usize];
            let mono = Audio::Float(FloatBlock {
                sample_rate: RATE,
                channels: 1,
                len: samples.len(),
                samples: &samples,
            });
            assert!(w.add(&mono, w.begin, &[0, 0]).unwrap().is_break());
            let frames = w.encode(false).unwrap();
            assert_eq!(frames.first().unwrap().pts, previous);
            previous = frames.last().unwrap().pts + FRAME;
            assert_eq!(previous, boundary(to));
        }
    }

    #[test]
    fn cuts_join_cleanly_in_loud_bass_and_around_a_sudden_sound() {
        // Low sound that ends abruptly looks like an attack, so the samples given past the cut
        // must reach beyond what its last frame's window depends on. One decoder plays both
        // cuts' frames, first with the bass alone at the join, then with a sound after it.
        let cut = boundary(SECOND);
        for past in [i64::from(RATE / 4), 1250, 2300] {
            let samples: Vec<f32> = (0..2 * i64::from(RATE))
                .map(|n| {
                    let tone = 0.5 * (n as f32 * 0.03).sin();
                    let click = n >= cut + past && n < cut + past + 2000;
                    let sign = if n / 3 % 2 == 0 { 0.4 } else { -0.4 };
                    tone + if click { sign } else { 0.0 }
                })
                .collect();
            let audio = Audio::Float(FloatBlock {
                sample_rate: RATE,
                channels: 1,
                len: samples.len(),
                samples: &samples,
            });
            let config = pieria_headers::aac::parse_audio_specific_config(&[0x11, 0x90]).unwrap();
            let mut decoder = pieria_aac::Decoder::from_config(&config).unwrap();
            let mut decoded = Vec::new();
            for (from, to) in [(0, SECOND), (SECOND, 3 * SECOND / 2)] {
                let limits = Limits::default();
                let mut w = Window::new(from, to, HostAac::Stereo, &limits).unwrap();
                assert!(w.add(&audio, 0, &[0, 0]).unwrap().is_break());
                for frame in w.encode(false).unwrap() {
                    let block = decoder.decode(&frame.data).unwrap();
                    decoded.extend_from_slice(block.channel(0).unwrap());
                }
            }
            // The last frame before the cut and the samples up to the sound after it.
            let near = (cut - FRAME) as usize..(cut + past.min(FRAME) - 200) as usize;
            let worst = near
                .map(|n| (decoded[n] - samples[n]).abs())
                .fold(0.0, f32::max);
            assert!(worst < 0.02, "{past} past the cut: {worst}");
        }
    }

    #[test]
    fn short_batches_match_a_single_push_even_with_a_late_start() {
        let samples = (0..24_000)
            .map(|i| (i as f32 * 0.05).sin() * 0.1)
            .collect::<Vec<_>>();
        let encode = |single| {
            let mut w = Window::new(0, 600_000_000, HostAac::Stereo, &Limits::default()).unwrap();
            assert_eq!(w.samples.len(), 2 * 8 * FRAME as usize);
            if single {
                w.len = (w.end + FRAME - w.begin) as usize;
                w.samples.resize(2 * w.len, 0.);
            }
            let mut at = 9000;
            for part in samples.chunks(if single { samples.len() } else { 931 }) {
                let audio = Audio::Float(FloatBlock {
                    sample_rate: RATE,
                    channels: 1,
                    len: part.len(),
                    samples: part,
                });
                if w.add(&audio, at, &[0, 0]).unwrap().is_break() {
                    break;
                }
                at += part.len() as i64;
            }
            w.encode(false)
                .unwrap()
                .into_iter()
                .map(|f| (f.pts, f.data))
                .collect::<Vec<_>>()
        };
        assert_eq!(encode(false), encode(true));
    }

    #[test]
    fn a_short_track_cannot_replace_missing_audio_in_an_intermediate_cut() {
        let mut window = Window::new(0, SECOND, HostAac::Stereo, &Limits::default()).unwrap();
        let samples = vec![0.1; RATE as usize - 1000];
        let audio = Audio::Float(FloatBlock {
            sample_rate: RATE,
            channels: 1,
            len: samples.len(),
            samples: &samples,
        });
        assert!(window.add(&audio, 0, &[0, 0]).unwrap().is_continue());
        assert!(window.encode(false).is_err());
        let mut gap = Window::new(0, SECOND, HostAac::Stereo, &Limits::default()).unwrap();
        assert!(gap.add(&audio, 12_001, &[0, 0]).is_err());
    }

    #[test]
    fn refuse_invalid_or_empty_windows() {
        assert!(Window::new(0, MAX_WINDOW + 1, HostAac::Stereo, &Limits::default()).is_err());
        assert!(Window::new(1, 2, HostAac::Stereo, &Limits::default()).is_err());
        assert!(Window::new(-1, i64::MAX, HostAac::Stereo, &Limits::default()).is_err());
        let w = Window::new(0, SECOND, HostAac::Stereo, &Limits::default()).unwrap();
        assert!(w.encode(false).is_err());
    }
}
