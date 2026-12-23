//! Peak bitrate buffering of XLL data from successive extension substreams
//! (ETSI TS 102 114, table 7-7). A core frame and its residual must stay
//! paired even when a substream has sent future residuals in advance.
use super::{Error, Part, header, part};

const MAX_BYTES: usize = 64 * 1024;
const MAX_DELAY: u32 = 32;

/// Lossless audio scheduled for this DTS packet, or indexed seek pre-roll.
pub struct BufferedXll<'a> {
    /// A complete XLL frame. Absent only while synchronizing after a seek.
    pub xll: Option<&'a [u8]>,
    /// The asset's speaker mapping flag when present.
    pub one_to_one: Option<bool>,
    /// The number of bytes consumed from the current packet.
    pub size: usize,
}

/// The peak bitrate buffer of one DTS stream. Start empty for the first
/// packet. Only a caller seeking into the middle can discard a prefix.
#[derive(Default)]
pub struct LosslessBuffer {
    data: Vec<u8>,
    used: usize,
    seeking: bool,
    wait: u32,
}

fn unsupported() -> Error {
    Error::Unsupported {
        at: 0,
        what: "unsupported DTS-HD lossless frame schedule",
    }
}

impl LosslessBuffer {
    /// Allow a continuation and decoder lead-in at an indexed seek point.
    #[must_use]
    pub fn after_seek() -> Self {
        Self {
            seeking: true,
            ..Self::default()
        }
    }

    /// Accept the first DTS packet in `data`. Return `None` for a packet
    /// without XLL. A split frame needs a continuous stream of packets,
    /// at most 64 KiB of buffered data and at most 32 packets of delay.
    pub fn push(&mut self, data: &[u8]) -> Result<Option<BufferedXll<'_>>, Error> {
        let part = match part(data) {
            Ok(Some(found)) => found,
            other => {
                let pending = self.used < self.data.len() || self.wait > 0;
                *self = Self::default();
                other?;
                return if pending {
                    Err(unsupported())
                } else {
                    Ok(None)
                };
            }
        };
        if let Err(e) = self.accept(&part) {
            *self = Self::default();
            return Err(e);
        }
        let frame = self.data.get(..self.used).filter(|s| !s.is_empty());
        Ok(Some(BufferedXll {
            xll: frame,
            one_to_one: part.data.one_to_one,
            size: part.data.size,
        }))
    }

    fn accept(&mut self, part: &Part<'_>) -> Result<(), Error> {
        self.data.drain(..self.used);
        self.used = 0;
        let mut bytes = part.data.xll;
        let mut described = part.sync;
        if self.seeking {
            let Some((offset, delay)) = described else {
                // A seek can land in a continuation. A stream that never
                // advertises a sync must not consume unbounded pre-roll.
                if self.wait >= MAX_DELAY {
                    return Err(unsupported());
                }
                self.wait += 1;
                return Ok(());
            };
            bytes = bytes.get(offset..).ok_or_else(unsupported)?;
            self.wait = delay;
            self.seeking = false;
            described = Some((0, delay));
        }
        let queued = self.data.len();
        if queued.saturating_add(bytes.len()) > MAX_BYTES {
            return Err(unsupported());
        }
        self.data.extend_from_slice(bytes);
        if let Some((offset, delay)) = described {
            if delay > MAX_DELAY || delay < self.wait {
                return Err(unsupported());
            }
            if !bytes
                .get(offset..)
                .is_some_and(|b| b.starts_with(&header::SYNC.to_be_bytes()))
            {
                return Err(Error::Invalid {
                    at: part.start as u64,
                    what: "a DTS-HD lossless sync outside its announced position",
                });
            }
            // Every frame before the announced sync must end exactly
            // there. A bad offset or delay would pair unrelated samples.
            let mut before = self.data.get(..queued + offset).ok_or_else(unsupported)?;
            for _ in self.wait..delay {
                let size = header::Common::read(before)?.frame_size;
                before = before.get(size..).ok_or_else(unsupported)?;
            }
            if !before.is_empty() {
                return Err(unsupported());
            }
        }
        if self.wait > 0 {
            self.wait -= 1;
            return Ok(());
        }
        let size = header::Common::read(&self.data)?.frame_size;
        let frame = self.data.get(..size).ok_or_else(unsupported)?;
        if (queued > 0 || size < bytes.len()) && header::first_rate(frame) != Some(48_000) {
            return Err(unsupported());
        }
        self.used = size;
        Ok(())
    }
}
