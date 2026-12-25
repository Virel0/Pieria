//! The audio frames as the segments take them.

use std::sync::mpsc::Receiver;

use super::{AudioFrame, AudioSetup, Message, Run};
use crate::Failure;

/// The audio frames handed over, taken a segment at a time.
pub(crate) struct Queue {
    receive: Receiver<Message>,
    setup: Option<AudioSetup>,
    /// A frame read that belongs to a later segment.
    held: Option<AudioFrame>,
    ended: bool,
    /// Whether the run starts at a later segment and hasn't dropped the frames before it yet.
    later: bool,
}

impl Queue {
    pub(crate) fn new(receive: Receiver<Message>) -> Self {
        Self {
            receive,
            setup: None,
            held: None,
            ended: false,
            later: false,
        }
    }

    /// The queue of `run`: one from a later segment drops the frames before its first picture
    /// ([`Queue::start`]).
    pub(crate) fn of(run: Run, receive: Receiver<Message>) -> Self {
        Self {
            later: run.later_ns.is_some(),
            ..Self::new(receive)
        }
    }

    /// Before the run's first picture, shown at `first_ns`: in a run from a later segment,
    /// drops the frames shown before it, which a run from the first segment puts in the segment
    /// before.
    pub(crate) fn start(&mut self, first_ns: i64) -> Result<(), Failure> {
        if std::mem::take(&mut self.later) {
            self.until(Some(first_ns))?;
        }
        Ok(())
    }

    /// The stream's setup, waiting for the first block if need be.
    pub(crate) fn setup(&mut self) -> Result<AudioSetup, Failure> {
        while self.setup.is_none() && !self.ended {
            self.next()?;
        }
        self.setup
            .clone()
            .ok_or_else(|| Failure::new(4, "an audio stream with nothing after the start"))
    }

    /// The frames placed before `end_ns` ([`AudioSetup::from`]), or every frame left without it.
    pub(crate) fn until(&mut self, end_ns: Option<i64>) -> Result<Vec<AudioFrame>, Failure> {
        let setup = self.setup()?;
        let mut out = Vec::new();
        loop {
            if self.held.is_none() && !self.ended {
                self.next()?;
            }
            let Some(frame) = self.held.take() else {
                return Ok(out);
            };
            if end_ns.is_some_and(|end| setup.from(&frame, end)) {
                self.held = Some(frame);
                return Ok(out);
            }
            out.push(frame);
        }
    }

    /// The next frame, or none once the stream has ended.
    pub(crate) fn frame(&mut self) -> Result<Option<AudioFrame>, Failure> {
        while self.held.is_none() && !self.ended {
            self.next()?;
        }
        Ok(self.held.take())
    }

    /// Takes the next message: a frame into `held`, the setup, or the end.
    fn next(&mut self) -> Result<(), Failure> {
        match self.receive.recv() {
            Ok(Message::Setup(s)) => self.setup = Some(s),
            Ok(Message::Frame(f)) => self.held = Some(f),
            Ok(Message::End(result)) => {
                self.ended = true;
                result?;
            }
            Err(_) => {
                self.ended = true;
                return Err(Failure::new(4, "the audio thread stopped"));
            }
        }
        Ok(())
    }
}
