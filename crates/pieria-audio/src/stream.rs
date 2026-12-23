//! A stream whose frames run together, as a raw file or a transport stream's packets give
//! them, decoded as its bytes come in.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits};

use crate::frames::{AHEAD, Frames, Place, Tally};
use crate::sink::Sink;

/// A raw AC-3, E-AC-3 or DTS stream, as a file or a transport stream's packets run its frames
/// together: bytes come in, and frames are decoded as soon as enough follow them. Where no frame
/// decodes, the bytes are stepped over one at a time until one does, as after damage; a TrueHD
/// unit whose own checks pass is stepped over whole. A form not decoded, found in a frame whose
/// own checks pass, ends the stream instead, so that no job succeeds with a gap.
#[derive(Debug, Default)]
pub(crate) struct ByteStream {
    data: Vec<u8>,
    at: usize,
    /// The stream's bytes already let go of.
    gone: u64,
}

impl ByteStream {
    /// Takes `bytes` in, within `limits`.
    pub(crate) fn push(&mut self, bytes: &[u8], limits: &Limits) -> Result<(), Error> {
        if self.at > 0 {
            self.data.drain(..self.at);
            self.gone += self.at as u64;
            self.at = 0;
        }
        let held = self.data.len().saturating_add(bytes.len());
        limits.allocation(held as u64, 0)?;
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
            frames.place(Place::Byte(self.gone + self.at as u64));
            match frames.decode(rest, sink) {
                Ok(sent) => {
                    let (flow, used) = sent?;
                    tally.decoded += 1;
                    self.at += used.clamp(1, rest.len());
                    if flow.is_break() {
                        return Ok(flow);
                    }
                }
                Err(e) if frames.exact() => return Err(e),
                Err(Error::Truncated { .. }) if end && !frames.checked() => {
                    return Ok(ControlFlow::Continue(()));
                }
                // Checked frames that look cut short are stepped over a byte at a time like any
                // other damage: a false sync's length can run past the end of the data, and
                // nothing after a real cut-short frame decodes.
                Err(e @ Error::Unsupported { .. }) if frames.refused() => return Err(e),
                Err(e) => {
                    tally.failed(e)?;
                    // A TrueHD unit whose framing passes its checks but that didn't decode (its
                    // lossless check failed, or it came before a restart header) is stepped
                    // over whole, so that the next unit is the one decoded next.
                    self.at += frames.truehd_unit(rest).unwrap_or(1);
                }
            }
        }
    }
}
