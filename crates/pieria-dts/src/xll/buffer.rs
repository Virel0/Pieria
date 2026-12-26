//! Peak bitrate buffering of XLL data from successive extension substreams
//! (ETSI TS 102 114, table 7-7). A core frame and its residual must stay
//! paired even when a substream has sent future residuals in advance.
use super::{Error, Part, header, part};

const MAX_BYTES: usize = 64 * 1024;
// A run of small, early residuals can exceed one frame's limit.
const MAX_BUFFERED: usize = 96 * 1024;
const MAX_DELAY: u32 = 32;

/// Lossless audio scheduled for this DTS packet, or indexed seek pre-roll.
pub struct BufferedXll<'a> {
    /// A complete XLL frame. Absent only while synchronizing after a seek or a loss.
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
    /// Whether the stream may be joined midway: after an indexed seek, or once a frame of it
    /// came out whole.
    joined: bool,
    /// Whether `seeking` is after a loss rather than an indexed seek.
    lost: bool,
}

fn unsupported() -> Error {
    Error::Unsupported {
        at: 0,
        what: "unsupported DTS-HD lossless frame schedule",
    }
}

/// The frame of a packet that holds one whole and nothing of the next, due with it: what
/// [`super::lossless_data`] takes. It needs no buffer, so its rate isn't held to the buffer's,
/// and bytes after it that start no frame are padding.
fn alone<'a>(part: &Part<'a>) -> Option<&'a [u8]> {
    if part.sync.is_some_and(|sync| sync != (0, 0)) {
        return None;
    }
    let size = header::Common::read(part.data.xll).ok()?.frame_size;
    let (frame, rest) = part.data.xll.split_at_checked(size)?;
    let sync = header::SYNC.to_be_bytes();
    let next = !rest.is_empty() && rest.iter().zip(&sync).all(|(a, b)| a == b);
    (!next && size <= MAX_BYTES).then_some(frame)
}

fn frame_size(bytes: &[u8]) -> Result<usize, Error> {
    let size = header::Common::read(bytes)?.frame_size;
    (size <= MAX_BYTES).then_some(size).ok_or_else(unsupported)
}

impl LosslessBuffer {
    /// Allow a continuation and decoder lead-in at an indexed seek point.
    #[must_use]
    pub fn after_seek() -> Self {
        Self {
            seeking: true,
            joined: true,
            ..Self::default()
        }
    }

    /// Say that packets are missing before the next one, or that one was damaged. What is
    /// queued goes, as nothing tells which core it belongs to. A stream under way is picked up
    /// again at the next announced sync, its delay saying which packet that frame is due with;
    /// one that never started still has to start cleanly.
    pub fn missed(&mut self) {
        *self = Self {
            seeking: self.joined,
            joined: self.joined,
            lost: self.joined,
            ..Self::default()
        };
    }

    /// Accept the first DTS packet in `data`. Return `None` for a packet
    /// without XLL. A split frame needs a continuous stream of packets,
    /// at most 96 KiB of buffered data, 64 KiB per XLL frame or component
    /// and at most 32 packets of delay.
    pub fn push<'a>(&'a mut self, data: &'a [u8]) -> Result<Option<BufferedXll<'a>>, Error> {
        let part = match part(data) {
            Ok(Some(found)) => found,
            other => {
                let pending = self.used < self.data.len() || self.wait > 0;
                self.missed();
                other?;
                return if pending {
                    Err(unsupported())
                } else {
                    Ok(None)
                };
            }
        };
        let queued = self.used < self.data.len() || self.wait > 0 && !self.seeking;
        if let Some(xll) = alone(&part).filter(|_| !queued) {
            *self = Self {
                joined: true,
                ..Self::default()
            };
            return Ok(Some(BufferedXll {
                xll: Some(xll),
                one_to_one: part.data.one_to_one,
                size: part.data.size,
            }));
        }
        if let Err(e) = self.accept(&part) {
            self.missed();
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
                if self.lost {
                    return Err(Error::Invalid {
                        at: part.start as u64,
                        what: "DTS-HD lossless data going on from a frame that was lost",
                    });
                }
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
            self.lost = false;
            described = Some((0, delay));
        }
        let queued = self.data.len();
        let required = queued.saturating_add(bytes.len());
        if bytes.len() > MAX_BYTES || required > MAX_BUFFERED {
            return Err(unsupported());
        }
        // Ordinary Vec growth could double 64 KiB to 128 KiB.
        if required > self.data.capacity() {
            let capacity = required.next_power_of_two().min(MAX_BUFFERED);
            self.data.reserve_exact(capacity - queued);
        }
        self.data.extend_from_slice(bytes);
        if required > MAX_BYTES {
            // The extra space is only for successive frames. Require the
            // next common header at the exact end of the first frame.
            let size = frame_size(&self.data)?;
            frame_size(self.data.get(size..).ok_or_else(unsupported)?)?;
        }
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
                let size = frame_size(before)?;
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
        let size = frame_size(&self.data)?;
        let frame = self.data.get(..size).ok_or_else(unsupported)?;
        if (queued > 0 || size < bytes.len()) && header::first_rate(frame) != Some(48_000) {
            return Err(unsupported());
        }
        self.used = size;
        self.joined = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::indexing_slicing,
        reason = "a test stops at the first surprise"
    )]
    use super::*;
    use crate::{LosslessData, lossless_data};

    fn component(xll: &[u8]) -> Part<'_> {
        Part {
            start: 0,
            sync: None,
            data: LosslessData {
                xll,
                one_to_one: Some(true),
                size: xll.len(),
            },
        }
    }

    #[test]
    fn only_successive_frames_can_use_the_larger_queue() {
        let source = include_bytes!("../../tests/files/xll-stereo.dtshd");
        let frame = lossless_data(source).unwrap().unwrap().xll;
        let data = frame.repeat((MAX_BUFFERED + frame.len() + 1).div_ceil(frame.len()));
        let mut buffer = LosslessBuffer::default();
        assert!(buffer.accept(&component(&data[..MAX_BYTES + 1])).is_err());
        assert_eq!(buffer.data.capacity(), 0);
        for extra in [0, 1] {
            let mut buffer = LosslessBuffer::default();
            buffer.accept(&component(&data[..MAX_BYTES])).unwrap();
            let end = MAX_BUFFERED + frame.len() + extra;
            let accepted = buffer.accept(&component(&data[MAX_BYTES..end]));
            if extra == 0 {
                accepted.unwrap();
                assert_eq!(buffer.data.len(), MAX_BUFFERED);
                assert!(buffer.data.capacity() <= MAX_BUFFERED);
            } else {
                assert!(accepted.is_err());
                assert!(buffer.data.capacity() <= MAX_BYTES);
            }
        }
    }
}
