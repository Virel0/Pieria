//! `--audio-codec copy`: the stream's frames as the file stores them, read, timed and placed as
//! `pieria remux` copies them beside copied video ([`AudioCopy`]).
//!
//! Every run counts the track from the file's start, so a run from a later segment counts its
//! times in samples from the same frame as a run from the first and shows the same frames at the
//! same times, where `remux`'s copy from a later keyframe counts afresh from there. A frame falls
//! in the segment whose first picture is the last shown at or before the time the file stores
//! for it. The first segment has what comes before its first picture too, but where the segments
//! start part way into the file, nothing stored before that start.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender};
use std::thread::{self, Scope, ScopedJoinHandle};

use pieria_core::{Error, Limits, buffers};
use pieria_probe::{Codec, Stream};
use pieria_remux::{AudioCopy, File, Packet, cut_short};

use super::super::video::{nanoseconds, shown};
use super::{AudioFrame, AudioSetup, Described, FRAMES_AHEAD, Message, Queue, Run};
use crate::{Failure, failure};

/// A stream to copy: how it's read, and what the containers are told of it.
pub(crate) struct Copying {
    copy: AudioCopy,
    setup: AudioSetup,
    /// Where the file's edit list ends the sound, in nanoseconds: a whole file has none after it.
    ends_ns: i64,
}

impl Copying {
    /// Sets up copying `stream` of `file` into MP4 (`mp4`), fragmented or whole, or MPEG-TS;
    /// status 4 where the container can't carry it.
    pub(crate) fn new(
        (source, file): (super::super::Media<'_>, &File<'_>),
        stream: &Stream,
        mp4: bool,
    ) -> Result<Self, Failure> {
        let limits = Limits::default();
        let copy = AudioCopy::new(source, file, stream, mp4, &limits).map_err(failure)?;
        let details = match &stream.details {
            pieria_probe::Details::Audio(a) => Some(a),
            _ => None,
        };
        let clock = copy.clock().timescale;
        let channels = details.and_then(|a| a.channels);
        let setup = AudioSetup {
            config: [0; 2],
            sample_rate: details.and_then(|a| a.sample_rate).unwrap_or(clock),
            channels: channels.and_then(|c| u8::try_from(c).ok()).unwrap_or(0),
            bit_rate: 0,
            described: Some(Arc::new(Described {
                carried: copy.carried().clone(),
                clock,
                aac: stream.codec == Codec::Aac,
            })),
        };
        let ends_ns = shown(file, stream.id).map_or(i64::MAX, |(_, to)| to);
        Ok(Self {
            copy,
            setup,
            ends_ns,
        })
    }

    /// Starts a thread in `scope` that reads the frames of `file` for `run`; gives the queue
    /// they come through, and the thread.
    pub(crate) fn spawn<'scope>(
        &'scope self,
        scope: &'scope Scope<'scope, '_>,
        (source, file): (super::super::Media<'scope>, &'scope File<'_>),
        run: Run,
    ) -> Result<(Queue, ScopedJoinHandle<'scope, ()>), Failure> {
        let (send, frames) = mpsc::sync_channel(FRAMES_AHEAD);
        let thread = thread::Builder::new()
            .spawn_scoped(scope, move || {
                let ended = self.send((source, file), run, &send);
                // Nobody may be listening: then nothing needs to know.
                let _ = send.send(Message::End(ended));
            })
            .map_err(|_| failure(Error::Thread))?;
        Ok((Queue::of(run, frames), thread))
    }

    /// Sends the setup, then the frames of `run`, each once the next says how long it lasts.
    /// Stops early, without an error, if nobody is listening any more.
    fn send(
        &self,
        (source, file): (super::super::Media<'_>, &File<'_>),
        run: Run,
        send: &SyncSender<Message>,
    ) -> Result<(), Failure> {
        if send.send(Message::Setup(self.setup.clone())).is_err() {
            return Ok(());
        }
        // A run from the file's start keeps an encoder's priming, stored before zero.
        let from_ns = run
            .later_ns
            .or_else(|| (run.from_ns > 0).then_some(run.from_ns));
        let mut held: Option<Packet> = None;
        let mut lasted = 0;
        let hand_on = |packet: Packet, lasts: i64| {
            let frame = AudioFrame {
                samples: packet.pts,
                placed: packet.dts,
                lasts,
                data: packet.data,
            };
            if from_ns.is_some_and(|from| !self.setup.from(&frame, from)) {
                buffers::give(frame.data);
                return ControlFlow::Continue(());
            }
            match send.send(Message::Frame(frame)) {
                Ok(()) => ControlFlow::Continue(()),
                Err(_) => ControlFlow::Break(()),
            }
        };
        let limits = Limits::default();
        let ended = self
            .copy
            .each_near(source, file, &limits, from_ns, |packet| {
                let next = packet.pts;
                let clock = (1, u64::from(self.copy.clock().timescale));
                if run.whole && nanoseconds(next, clock) >= self.ends_ns {
                    return Ok(ControlFlow::Break(()));
                }
                Ok(match held.replace(packet) {
                    Some(before) => {
                        lasted = next.saturating_sub(before.pts).max(0);
                        hand_on(before, lasted)
                    }
                    None => ControlFlow::Continue(()),
                })
            });
        if run.whole || cut_short(source, file, &ended, &limits).is_none() {
            ended.map_err(failure)?;
        }
        if let Some(last) = held {
            // The file's last frame lasts as it says, or as the one before.
            let lasts = last.duration.and_then(|d| i64::try_from(d).ok());
            let _ = hand_on(last, lasts.unwrap_or(lasted));
        }
        Ok(())
    }
}
