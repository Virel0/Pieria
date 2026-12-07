//! Times for the audio frames of a Matroska block, laced or not, as ffmpeg's reading of the file
//! gives them (`docs/observations/ts-audio-only.md`): a block lasting B ticks, its BlockDuration
//! or, without one, its n frames' DefaultDuration added up and rounded down, has its k-th frame
//! at floor(k·B/n) ticks after the block's time, lasting up to the next frame's place, the last
//! up to B.

use std::ops::ControlFlow;

use pieria_core::Error;

use crate::{Packet, Role};

/// The frames of the audio block being read, held until the block is whole.
#[derive(Debug)]
pub(super) struct Laces {
    /// The track's DefaultDuration, in nanoseconds.
    default_ns: Option<u64>,
    /// Nanoseconds per tick.
    scale: u64,
    /// The block being held: its time (codec delay taken off), its BlockDuration in ticks and
    /// whether it's a keyframe.
    block: Option<(i64, Option<u64>, bool)>,
    frames: Vec<Vec<u8>>,
}

impl Laces {
    /// For a track whose DefaultDuration is `default_ns`, in a file whose ticks are `scale`
    /// nanoseconds. Each frame is handed on with its part of its block's duration, which an
    /// audio-only copy's list adds up.
    pub(super) fn new(default_ns: Option<u64>, scale: u64) -> Self {
        Self {
            default_ns,
            scale: scale.max(1),
            block: None,
            frames: Vec::new(),
        }
    }

    /// Takes the next frame of the track: frames of one block share its time and duration.
    /// Hands on the block before when this frame starts a new one.
    pub(super) fn push(
        &mut self,
        block: (i64, Option<u64>, bool),
        data: Vec<u8>,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        let same = self
            .block
            .is_some_and(|(t, d, _)| t == block.0 && d == block.1);
        let flow = if same {
            ControlFlow::Continue(())
        } else {
            let flow = self.finish(each)?;
            self.block = Some(block);
            flow
        };
        self.frames.push(data);
        Ok(flow)
    }

    /// Hands on the block held, if any.
    pub(super) fn finish(
        &mut self,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        let Some((time, block_duration, keyframe)) = self.block.take() else {
            return Ok(ControlFlow::Continue(()));
        };
        let n = u64::try_from(self.frames.len()).unwrap_or(u64::MAX).max(1);
        let default = self.default_ns.map(|ns| ns / self.scale);
        let lasts = block_duration.or_else(|| {
            self.default_ns
                .map(|ns| u64::try_from(u128::from(ns) * u128::from(n) / u128::from(self.scale)))
                .and_then(Result::ok)
        });
        if n > 1 && lasts.is_none() {
            self.frames.clear();
            return Err(Error::Unsupported {
                at: 0,
                what: "laced audio frames without a default duration",
            });
        }
        let place = |k: u64| {
            let ticks = u128::from(lasts.unwrap_or(0)) * u128::from(k) / u128::from(n);
            u64::try_from(ticks).unwrap_or(u64::MAX)
        };
        let mut flow = ControlFlow::Continue(());
        for (k, data) in (0..).zip(self.frames.drain(..)) {
            let (at, next) = (place(k), place(k + 1));
            let duration = match lasts {
                Some(_) => Some(next.saturating_sub(at)),
                None => default,
            };
            let pts = time.saturating_add(i64::try_from(at).unwrap_or(i64::MAX));
            if flow.is_continue() {
                flow = each(Packet {
                    role: Role::Audio,
                    pts,
                    dts: pts,
                    duration,
                    keyframe,
                    data,
                })?;
            }
        }
        Ok(flow)
    }
}

#[cfg(test)]
mod tests;
