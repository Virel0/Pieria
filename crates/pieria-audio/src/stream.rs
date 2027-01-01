//! A stream whose frames run together, as a raw file or a transport stream's packets give
//! them, decoded as its bytes come in.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits};
pub(crate) use pieria_ts::Stamps;

use crate::frames::{AHEAD, Frames, Place, Skipped, Tally};
use crate::sink::{Lost, Sink};

/// A raw AC-3, E-AC-3 or DTS stream, as a file or a transport stream's packets run its frames
/// together: bytes come in, and frames are decoded as soon as enough follow them. Where no frame
/// decodes, the bytes are stepped over one at a time until one does, as after damage; a TrueHD
/// unit whose own checks pass is stepped over whole. A form not decoded, found in a frame whose
/// own checks pass, ends the stream instead, so that no job succeeds with a gap.
#[derive(Debug, Default)]
pub(crate) struct ByteStream {
    data: Vec<u8>,
    at: usize,
    stamps: Stamps,
    /// What was stepped over since the last frame decoded.
    skipped: Skipped,
    last: Last,
}

/// The last frame decoded.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Last {
    /// The bytes it took, and what was stepped over right before it.
    pub(crate) bytes: usize,
    pub(crate) skipped: Skipped,
    /// Its place in the file, where the packets' [stated](ByteStream::push_stated) times are theirs.
    pub(crate) place: u64,
    /// The bytes such a frame takes: the mean of those lately decoded.
    mean: f64,
}

impl ByteStream {
    /// Takes `bytes` in as [`ByteStream::push`] does, a transport stream's packet with its time.
    pub(crate) fn push_stated(
        &mut self,
        bytes: &[u8],
        pts: Option<u64>,
        limits: &Limits,
    ) -> Result<(), Error> {
        self.stamps.note(self.data.len(), pts);
        self.push(bytes, limits)
    }

    /// The last frame decoded.
    pub(crate) fn last(&self) -> Last {
        self.last
    }

    /// Takes `bytes` in, within `limits`.
    pub(crate) fn push(&mut self, bytes: &[u8], limits: &Limits) -> Result<(), Error> {
        // Letting go of the bytes done with moves all the others. A container's chunks may be a
        // hundredth of those, so it's put off until as many are done with, or room is needed.
        let after = |held: usize| limits.allocation(held.saturating_add(bytes.len()) as u64, 0);
        let kept = self.data.len().saturating_sub(self.at);
        if self.at >= kept || after(self.data.len()).is_err() {
            self.data.drain(..self.at);
            self.stamps.drop(self.at);
            self.at = 0;
        }
        after(self.data.len())?;
        self.data.extend_from_slice(bytes);
        Ok(())
    }

    /// Decodes and sends on every frame with at least [`AHEAD`] bytes after its start, or, at
    /// the stream's `end`, every frame there is.
    pub(crate) fn drain(
        &mut self,
        frames: &mut Frames,
        sink: &mut Sink<'_, '_>,
        tally: &mut Tally,
        end: bool,
    ) -> Result<ControlFlow<()>, Error> {
        loop {
            let rest = self.data.get(self.at..).unwrap_or_default();
            if rest.is_empty() || (!end && rest.len() < AHEAD) {
                return Ok(ControlFlow::Continue(()));
            }
            frames.place(Place::Byte(self.stamps.byte(self.at)));
            if let Some(pts) = self.stamps.at(self.at) {
                sink.state(pts);
            }
            if self.skipped.bytes > 0 && self.last.bytes > 0 {
                sink.stepped_over(Lost {
                    frames: self.skipped.frames,
                    loose: self.skipped.loose,
                    mean: self.last.mean,
                    after: (self.last.place, self.last.bytes),
                    place: self.stamps.place(self.at),
                });
            }
            match frames.decode(rest, sink) {
                Ok(sent) => {
                    let (flow, used) = sent?;
                    tally.decoded += 1;
                    let used = used.clamp(1, rest.len());
                    let mean = match self.last.bytes {
                        0 => used as f64,
                        _ => self.last.mean + (used as f64 - self.last.mean) / 16.0,
                    };
                    self.last = Last {
                        bytes: used,
                        skipped: std::mem::take(&mut self.skipped),
                        place: self.stamps.place(self.at),
                        mean,
                    };
                    self.at += used;
                    if flow.is_break() {
                        return Ok(flow);
                    }
                }
                Err(e) if frames.exact() => return Err(e),
                // A damaged frame may read past its own end too, with others after it.
                Err(Error::Truncated { .. })
                    if end && !frames.checked() && !whole(frames, rest) =>
                {
                    return Ok(ControlFlow::Continue(()));
                }
                // Checked frames that look cut short are stepped over a byte at a time like any
                // other damage: a false sync's length can run past the end of the data, and
                // nothing after a real cut-short frame decodes.
                Err(e @ Error::Unsupported { .. }) if frames.refused() => return Err(e),
                Err(e) => {
                    sink.broken(tally.failed(e)?);
                    // A TrueHD unit whose framing passes its checks but that didn't decode (its
                    // lossless check failed, or it came before a restart header) is stepped
                    // over whole, so that the next unit is the one decoded next.
                    let over = frames.truehd_unit(rest).unwrap_or(1);
                    self.skipped.step(frames.framing(), rest, over);
                    self.at += over;
                }
            }
        }
    }
}

/// Whether the frame `data` starts with is there to its end, by its header.
fn whole(frames: &Frames, data: &[u8]) -> bool {
    let length = frames.framing().and_then(|f| f.length(data));
    length.is_some_and(|length| length <= data.len())
}

#[cfg(test)]
mod tests;
