//! The Xing or Info frame an encoder puts first (`docs/observations/mp3-gapless.md`): a frame
//! of no audio whose main data starts with `Xing` or `Info`, then flags saying which of the
//! frame count, byte count, seek table and quality follow; then, from LAME and ffmpeg, a nine
//! byte encoder name and, 21 bytes after its start, the encoder's delay and padding in 12 bits
//! each. Pieria's encoder writes the same (`encoder::info`).

use crate::header::Header;

/// Samples a decoder's output runs behind its input: both decoders measured leave out this
/// many more than an Info frame's delay (`docs/observations/mp3-gapless.md`).
pub const DECODER_DELAY: u32 = 529;

/// What an Info frame says about the stream after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// Audio frames after this one, if given.
    pub frames: Option<u32>,
    /// The encoder's delay and padding in samples, if an encoder name we've seen gives them.
    pub gapless: Option<(u32, u32)>,
}

impl Info {
    /// The Xing or Info frame `frame` (a whole frame) is, if it is one.
    pub fn parse(frame: &[u8]) -> Option<Self> {
        let header = Header::parse(frame).ok()?;
        let at = header.side_start() + header.side_length();
        let tag = frame.get(at..at + 4)?;
        if tag != b"Xing" && tag != b"Info" {
            return None;
        }
        let word = |i: usize| -> Option<u32> {
            let bytes: [u8; 4] = frame.get(i..i + 4)?.try_into().ok()?;
            Some(u32::from_be_bytes(bytes))
        };
        let flags = word(at + 4)?;
        let mut next = at + 8;
        let frames = if flags & 1 != 0 {
            next += 4;
            word(next - 4)
        } else {
            None
        };
        for (flag, size) in [(2, 4), (4, 100), (8, 4)] {
            if flags & flag != 0 {
                next += size;
            }
        }
        let name = frame.get(next..next + 4)?;
        // Pieria's encoder writes the same fields after its own name.
        let ours = frame.get(next..next + 6) == Some(b"Pieria".as_slice());
        let gapless = if name == b"LAME" || name == b"Lavc" || ours {
            let bytes = frame.get(next + 21..next + 24)?;
            let v = bytes.iter().fold(0u32, |a, &b| a << 8 | u32::from(b));
            Some((v >> 12, v & 0xFFF))
        } else {
            None
        };
        Some(Self { frames, gapless })
    }

    /// The samples per channel to drop from the start of the decoded stream, and how many to
    /// keep after them, for `frames` frames of `samples` each, as both decoders measured trim.
    pub fn trim(&self, frames: u64, samples: u64) -> Option<(u64, u64)> {
        let (delay, padding) = self.gapless?;
        let total = self.frames.map_or(frames, u64::from) * samples;
        let keep = total.checked_sub(u64::from(delay) + u64::from(padding))?;
        Some((u64::from(delay) + u64::from(DECODER_DELAY), keep))
    }
}

#[cfg(test)]
mod tests;
