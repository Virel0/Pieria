//! The Info frame that goes before a stream's frames (`docs/observations/mp3-gapless.md`): a
//! frame of no audio, its side information all zeros, whose main data starts with `Info` (a
//! constant bit rate) or `Xing` (a quality), then flags 15 and the frame count, the byte count,
//! a 100-entry seek table and a quality of 0, as ffmpeg's muxer writes them; then a nine-byte
//! encoder name, `Pieria`, and 21 bytes after its start the encoder's delay and padding in 12 bits
//! each, then the bytes again, as a length (`docs/observations/mp3-writing.md`).

use super::DELAY;
use super::settings::{Rate, Settings};
use super::syntax::header;
use crate::DECODER_DELAY;

/// The name the Info frame gives, which `Info::parse` reads delay and padding for.
pub const NAME: [u8; 9] = *b"Pieria\0\0\0";

/// The bytes from the tag to the end of the encoder fields: the tag and flags (8), frame and
/// byte counts (8), the seek table (100), the quality (4), and 36 from the name on.
const TAG_BYTES: usize = 156;

/// The encoder's delay as an Info frame gives it: the samples before the input's first that a
/// decoder which trims `DECODER_DELAY` itself still gives.
pub const ENCODER_DELAY: usize = DELAY - DECODER_DELAY as usize;

/// What the Info frame says about the stream after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    /// Each frame's bytes, in order.
    pub frames: Vec<u32>,
    /// Samples per channel given to the encoder.
    pub samples: u64,
}

/// The bit rate index of the Info frame: the stream's own at a constant bit rate where the tag
/// fits in its frame, else the lowest whose frame holds it, as ffmpeg's muxer chooses.
fn index(settings: &Settings) -> u8 {
    let room = |i: u8| settings.frame_bytes(i) >= 4 + settings.side_bytes() + TAG_BYTES;
    if let Rate::Constant(bits) = settings.rate
        && let Some(own) = settings.bitrate_index(bits)
        && room(own)
    {
        return own;
    }
    (1..=14u8).find(|&i| room(i)).unwrap_or(14)
}

/// The Info frame's length in bytes, for room to be left before the frames.
pub fn length(settings: &Settings) -> usize {
    settings.frame_bytes(index(settings))
}

/// The Info frame for `stream`, coded with `settings`: [`length`] bytes.
pub fn frame(settings: &Settings, stream: &Stream) -> Vec<u8> {
    let length = length(settings);
    let mut out = Vec::with_capacity(length);
    out.extend_from_slice(&header(settings, index(settings), false, false));
    out.resize(4 + settings.side_bytes(), 0);
    out.extend_from_slice(match settings.rate {
        Rate::Constant(_) => b"Info",
        Rate::Quality(_) => b"Xing",
    });
    out.extend_from_slice(&15u32.to_be_bytes());
    let frames = stream.frames.len() as u64;
    let audio: u64 = stream.frames.iter().map(|&b| u64::from(b)).sum();
    let bytes = length as u64 + audio;
    let word = |v: u64| u32::try_from(v).unwrap_or(u32::MAX).to_be_bytes();
    out.extend_from_slice(&word(frames));
    out.extend_from_slice(&word(bytes));
    out.extend_from_slice(&seek_table(length as u64, &stream.frames, bytes));
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&NAME);
    out.extend_from_slice(&[0; 12]);
    let total = frames * settings.frame_samples() as u64;
    let padding = total.saturating_sub(ENCODER_DELAY as u64 + stream.samples);
    let gapless = (ENCODER_DELAY as u32 & 0xFFF) << 12 | (padding.min(0xFFF) as u32);
    out.extend_from_slice(&[(gapless >> 16) as u8, (gapless >> 8) as u8, gapless as u8]);
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&word(bytes));
    out.resize(length, 0);
    out
}

/// The seek table: for each percent of the frames, the position of the frame it starts at (the
/// Info frame of `first` bytes counted) as a 256th of the stream's `bytes`.
fn seek_table(first: u64, frames: &[u32], bytes: u64) -> [u8; 100] {
    let mut table = [0u8; 100];
    let count = frames.len() as u64;
    let mut position = first;
    let mut next = 0usize;
    for (i, slot) in table.iter_mut().enumerate() {
        let frame = (i as u64 * count / 100) as usize;
        while next < frame {
            position += u64::from(frames.get(next).copied().unwrap_or(0));
            next += 1;
        }
        *slot = (256 * position / bytes.max(1)).min(255) as u8;
    }
    table
}

#[cfg(test)]
mod tests;
