//! Where a later run starts reading the audio, so that a seek doesn't wait for everything before it
//! to be decoded: a little before its first frame, where the container's index finds it and the
//! source decodes to the same samples from there as from its start.
//!
//! `pieria_audio::each_block_from` says which sample of the stream a block starts with: in Matroska
//! it works that out from times coarser than a sample, over the second it reads before the place
//! asked for. Where the file's times leave a gap, or a frame doesn't decode, the later run follows
//! the times and the full run its count of samples.

use std::ffi::OsString;
use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_probe::{Codec, Container};

use super::{Run, Start, Take, Wanted, run_in, shape};
use crate::{Failure, failure, open};

/// Where a later run starts reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Near {
    /// The time to start at or before, in nanoseconds on the file's timeline.
    from_ns: u64,
    /// Where the stream's first sample sits on that timeline, in samples.
    first: i64,
    /// The first sample of the stream the run keeps.
    cut: u64,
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
            Container::Matroska | Container::WebM | Container::Mp4 | Container::QuickTime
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
        let mut first = None;
        pieria_audio::each_block_from(
            &source,
            Some(wanted.stream),
            &limits,
            0,
            |_| {},
            |audio, _, at| {
                first = Some((at, shape(audio).1));
                Ok(ControlFlow::Break(()))
            },
        )
        .map_err(failure)?;
        Ok(first.map(|(first, rate)| {
            let cut = Start::of(run, zero_ns, (rate, run_in(wanted))).cut;
            let at = first.saturating_add(i64::try_from(cut).unwrap_or(i64::MAX));
            let from_ns = i128::from(at) * 1_000_000_000 / i128::from(rate.max(1));
            Self {
                from_ns: u64::try_from(from_ns.max(0)).unwrap_or(u64::MAX),
                first,
                cut,
            }
        }))
    }

    /// Hands `block` stream `stream` of the file `name`, decoded from here. False, with nothing
    /// handed on, where the first block that decodes comes too late.
    pub(super) fn decoded(
        &self,
        name: &OsString,
        stream: usize,
        block: &mut Take<'_>,
    ) -> Result<bool, Failure> {
        let source = open(name)?;
        let limits = Limits::default();
        let (mut any, mut refused) = (false, None);
        let ended = pieria_audio::each_block_from(
            &source,
            Some(stream),
            &limits,
            self.from_ns,
            |_| {},
            |audio, speakers, at| {
                let at = u64::try_from(at.saturating_sub(self.first)).unwrap_or(0);
                if !any && at > self.cut {
                    return Ok(ControlFlow::Break(()));
                }
                any = true;
                block(audio, speakers, Some(at)).or_else(|f| {
                    refused = Some(f);
                    Ok(ControlFlow::Break(()))
                })
            },
        );
        match (refused, any) {
            (Some(f), _) => Err(f),
            // What's wrong shows from the start too, or isn't.
            (None, false) => Ok(false),
            (None, true) => ended.map(|_| true).map_err(failure),
        }
    }
}
