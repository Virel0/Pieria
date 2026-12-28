//! Where a later run starts reading the audio, so that a seek doesn't wait for everything before it
//! to be decoded: a little before its first frame, where the container's index finds it and the
//! source decodes to the same samples from there as from its start.
//!
//! Which of the stream's samples that is comes from the times of the blocks there
//! ([`Timeline::find`]), as the full run follows them too: across a gap that lost whole frames, both
//! have the later ones in the same place. Where the times leave it open, as after a gap of part of
//! a frame, the later run decodes from the stream's start.

use std::ffi::OsString;
use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_probe::{Codec, Container};

use super::super::end;
use super::super::timeline::{Found, Timeline};
use super::{Run, Start, Take, Wanted, run_in, shape};
use crate::{Failure, failure, open};

/// How long before a run's first sample its place has to be found, beside the second a decode from
/// midway starts early anyway: time for the blocks' times to agree on it.
const SOONER_NS: i64 = 500_000_000;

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
    /// Where `run` of the stream `wanted` names in the file `name` starts, its first sample at
    /// `zero_ns`; none where it's to be decoded from its start: a transport stream, whose times
    /// have to be followed from there, or a codec whose decoder may not settle to the same bits.
    pub(super) fn find(
        name: &OsString,
        wanted: &Wanted,
        (run, zero_ns): (Run, i64),
    ) -> Result<Option<Self>, Failure> {
        let source = open(name)?;
        let limits = Limits::default();
        let report = pieria_probe::probe(&source, &limits).map_err(failure)?;
        let indexed = matches!(
            report.container,
            Container::Matroska
                | Container::WebM
                | Container::Mp4
                | Container::QuickTime
                | Container::Avi
        );
        let settles = report.streams.get(wanted.stream).is_some_and(|s| {
            matches!(
                s.codec,
                Codec::Flac
                    | Codec::Alac
                    | Codec::Pcm
                    | Codec::TrueHd
                    | Codec::WavPack
                    | Codec::Dts
            )
        });
        if !indexed || !settles {
            return Ok(None);
        }
        let mut rate = None;
        let each = |audio: &pieria_audio::Audio<'_>, _: &[u32]| {
            rate = Some(shape(audio).1);
            Ok(ControlFlow::Break(()))
        };
        pieria_audio::each_block(&source, Some(wanted.stream), &limits, each).map_err(failure)?;
        let end_ns = end::of(&source)?.map(|end| end.saturating_sub(zero_ns));
        Ok(rate.map(|rate| {
            let cut = Start::of(run, zero_ns, (rate, run_in(wanted))).cut;
            let cut = i64::try_from(cut).unwrap_or(i64::MAX);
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
        let each = |audio: &pieria_audio::Audio<'_>, speakers: &[u32], timed| {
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
