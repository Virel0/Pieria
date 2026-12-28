//! Where a later run starts reading the audio, so that a seek doesn't wait for everything before it
//! to be decoded: a little before its first frame, where the container's index finds it. Sound to be
//! encoded without loss is read so only where the source decodes to the same samples from there as
//! from its start ([`exact`]); for AAC, whose run-in lasts seconds, a decoder that settles will do
//! ([`settled`]).
//!
//! Which of the stream's samples that is comes from the times of the blocks there
//! ([`Timeline::find`]), as the full run follows them too: across a gap that lost whole frames, both
//! have the later ones in the same place. Where the times leave it open, as after a gap of part of
//! a frame, the later run decodes from the stream's start.

use std::ffi::OsString;
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::Limits;
use pieria_probe::{Codec, Container};

use super::timeline::{Found, Timeline};
use super::{Run, Start, Wanted, decoded, end, lossless, shape};
use crate::aac::layout;
use crate::{Failure, failure, open};

/// How long before a run's first sample its place has to be found, beside the second a decode from
/// midway starts early anyway: time for the blocks' times to agree on it.
const SOONER_NS: i64 = 500_000_000;

/// What takes decoded blocks: each with the speakers its channels feed and, for the first where
/// decoding didn't start with the stream, its first sample's number in it.
pub(super) type Take<'a> =
    dyn FnMut(&Audio<'_>, &[u32], Option<u64>) -> Result<ControlFlow<()>, Failure> + 'a;

/// Hands `block` what `run` needs of the stream `wanted` names in the file `name`, its first sample
/// shown at `zero_ns`: from near its segment, or where nothing there decodes in time, or it's the
/// first, from the start.
pub(super) fn read(
    name: &OsString,
    wanted: &Wanted,
    (run, zero_ns): (Run, i64),
    block: &mut Take<'_>,
) -> Result<(), Failure> {
    if run.later_ns.is_some()
        && let Some(near) = Near::find(name, wanted, (run, zero_ns))?
        && near.decoded(name, wanted.stream, block)?
    {
        return Ok(());
    }
    let mut block = |audio: &Audio<'_>, speakers: &[u32]| block(audio, speakers, None);
    decoded(name, (wanted.stream, zero_ns), run.whole, &mut block)
}

/// Whether `codec` in `container` decodes to the same bits from midway as from its start.
fn exact(container: Container, codec: &Codec) -> bool {
    let indexed = held_in_tables(container) || container == Container::Avi;
    indexed
        && matches!(
            codec,
            Codec::Flac | Codec::Alac | Codec::Pcm | Codec::TrueHd | Codec::WavPack | Codec::Dts
        )
}

/// Whether `codec` in `container` decodes from midway, once settled, to what it does from its
/// start, but for noise a decoder makes up itself, as AC-3's dither. AVI gives compressed sound no
/// times of its own, so where a later run is in it isn't told as surely.
fn settled(container: Container, codec: &Codec) -> bool {
    let settles = matches!(
        codec,
        Codec::Aac | Codec::Ac3 | Codec::Eac3 | Codec::Mp3 | Codec::Mp2 | Codec::Mp1 | Codec::Opus
    );
    exact(container, codec) || held_in_tables(container) && settles
}

/// Whether `container` indexes its sound and says when each part of it is shown.
fn held_in_tables(container: Container) -> bool {
    use Container::{Matroska, Mp4, QuickTime, WebM};
    matches!(container, Matroska | WebM | Mp4 | QuickTime)
}

/// Where a later run starts reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Near {
    /// The time to start at or before, in nanoseconds on the file's timeline.
    from_ns: u64,
    /// The first sample of the stream the run keeps.
    cut: i64,
    /// Where the video ends, from the stream's first sample ([`Timeline::until`]).
    end_ns: Option<i64>,
}

impl Near {
    /// Where `run` of the stream `wanted` names in the file `name` starts reading, its first sample
    /// at `zero_ns`; none where it's to be decoded from its start: a transport stream, whose times
    /// have to be followed from there, or a codec whose decoder may not settle as it has to.
    pub(super) fn find(
        name: &OsString,
        wanted: &Wanted,
        (run, zero_ns): (Run, i64),
    ) -> Result<Option<Self>, Failure> {
        let lossless = wanted.codec.lossless();
        let settles = if lossless { exact } else { settled };
        let cut = |rate| match lossless {
            true => lossless::cut(wanted, (run, zero_ns), rate),
            false => Start::of(run, zero_ns, run.run_in, (rate, layout::rate_for(rate))).cut,
        };
        let source = open(name)?;
        let limits = Limits::default();
        let report = pieria_probe::probe(&source, &limits).map_err(failure)?;
        let codec = report.streams.get(wanted.stream).map(|s| &s.codec);
        if !codec.is_some_and(|codec| settles(report.container, codec)) {
            return Ok(None);
        }
        let mut rate = None;
        let each = |audio: &Audio<'_>, _: &[u32]| {
            rate = Some(shape(audio).1);
            Ok(ControlFlow::Break(()))
        };
        pieria_audio::each_block(&source, Some(wanted.stream), &limits, each).map_err(failure)?;
        let end_ns = end::of(&source)?.map(|end| end.saturating_sub(zero_ns));
        Ok(rate.map(|rate| {
            let cut = i64::try_from(cut(rate)).unwrap_or(i64::MAX);
            let after_ns = i128::from(cut) * 1_000_000_000 / i128::from(rate.max(1));
            let from_ns = i128::from(zero_ns) + after_ns - i128::from(SOONER_NS);
            Self {
                from_ns: u64::try_from(from_ns.max(0)).unwrap_or(u64::MAX),
                cut,
                end_ns,
            }
        }))
    }

    /// Hands `block` stream `stream` of the file `name`, decoded from here, the first block with its
    /// place in the stream. False, with nothing handed on, where that isn't told before the first
    /// sample the run keeps.
    pub(super) fn decoded(
        &self,
        name: &OsString,
        stream: usize,
        block: &mut Take<'_>,
    ) -> Result<bool, Failure> {
        let source = open(name)?;
        let limits = Limits::default();
        let mut timeline = Timeline::until(self.end_ns);
        let (mut any, mut refused, mut stopped) = (false, None, false);
        let mut fed: Vec<u32> = Vec::new();
        let each = |audio: &Audio<'_>, speakers: &[u32], timed| {
            if fed != speakers {
                fed = speakers.to_vec();
            }
            let handed = if any {
                timeline.place(audio, timed, &mut |audio| block(audio, speakers, None))
            } else {
                match timeline.find(audio, timed) {
                    Found::At(at) if at <= self.cut => {
                        any = true;
                        let first = u64::try_from(at).ok();
                        timeline.hand_on(audio, &mut |audio| block(audio, speakers, first))
                    }
                    Found::NotYet if timed.is_none_or(|t| t.at <= self.cut as f64) => {
                        return Ok(ControlFlow::Continue(()));
                    }
                    _ => return Ok(ControlFlow::Break(())),
                }
            };
            let flow = handed.unwrap_or_else(|f| {
                refused = Some(f);
                ControlFlow::Break(())
            });
            stopped = flow.is_break();
            Ok(flow)
        };
        let from = Some(self.from_ns);
        let ended = pieria_audio::each_block_timed(&source, Some(stream), &limits, from, each);
        if let Some(f) = refused {
            return Err(f);
        }
        // Without any, what's wrong shows from the start too, or isn't.
        if !any {
            return Ok(false);
        }
        // Only runs from a later segment start here.
        end::or_cut(&source, ended, false)?;
        if !stopped {
            let _ = timeline.finish(&mut |audio| block(audio, &fed, None))?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
