//! Copying from a transport stream, which has no index: its clock looked over first, a later
//! run's keyframe found by halving the file, and its frames read as the segments hold them.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits};
use pieria_remux::{
    Chunker, Clock, File, Form, Packet, Segmenter, Start, Streams, Tracks, each_packet,
    each_transport_packet, start_at, transport_copy_start, transport_rises,
};

use crate::{Failure, failure};

/// How many seconds of one track are held while the other's frames don't come: past how far
/// apart a transport stream has frames of the same time (a second, by H.222.0's 2.4.2.6), and
/// little enough to hold where a recording's sound stops.
const WAIT: u32 = 5;

/// Refuses a transport stream whose clock is seen to jump back, before anything is written, and
/// has its audio keep its stored times; does nothing to another file.
pub(super) fn check(
    source: &std::fs::File,
    file: &File<'_>,
    tracks: &mut Tracks,
) -> Result<(), Failure> {
    let File::Ts(ts) = file else {
        return Ok(());
    };
    tracks.audio_samples = None;
    for id in std::iter::once(tracks.video).chain(tracks.audio) {
        transport_rises(source, ts, id).map_err(failure)?;
    }
    Ok(())
}

/// Where reading starts for the keyframe of `video` shown at `pts`.
pub(super) fn start(
    source: &std::fs::File,
    file: &File<'_>,
    video: u64,
    pts: i64,
    limits: &Limits,
) -> Result<Start, Failure> {
    match file {
        File::Ts(ts) => transport_copy_start(source, ts, video, pts, limits),
        _ => start_at(source, file, video, pts, limits),
    }
    .map_err(failure)
}

/// What puts frames into segments and chunks: for a transport stream, holding a few seconds.
pub(super) fn placing(
    file: &File<'_>,
    (starts, from): (Vec<i64>, usize),
    clocks: (Clock, Option<Clock>),
) -> (Segmenter, Chunker) {
    let (segmenter, chunker) = (Segmenter::new(starts, from, clocks), Chunker::new());
    if !matches!(file, File::Ts(_)) {
        return (segmenter, chunker);
    }
    (
        segmenter.waiting_at_most(WAIT),
        chunker.waiting_at_most(WAIT, clocks),
    )
}

/// Hands `each` the frames of `tracks` from `start` until it says to stop, as fMP4's samples or
/// as MPEG-TS has them.
pub(super) fn read(
    (source, file): (&std::fs::File, &File<'_>),
    (tracks, streams): (&Tracks, &Streams<'_>),
    (fmp4, start): (bool, Option<Start>),
    limits: &Limits,
    each: &mut dyn FnMut(Packet) -> bool,
) -> Result<(), Error> {
    let each = |packet| {
        Ok(if each(packet) {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    };
    let File::Ts(ts) = file else {
        return each_packet(source, file, tracks, start, limits, each);
    };
    let form = if fmp4 { Form::Fmp4 } else { Form::Ts };
    each_transport_packet(source, ts, (tracks, streams), (form, start), limits, each)
}
