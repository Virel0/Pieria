//! Each stream's bit rate as ffprobe gives a stream's `bit_rate`, where it can be told exactly
//! (`docs/observations/stream-bit-rates.md`): from the bit rate a codec's frame header names,
//! from PCM's rate, channels and depth, or from a container's sample sizes over the stream's
//! duration.

use pieria_headers::{ac3, dts};

use crate::Codec;
use crate::report::Details;

/// The bit rate a codec's own headers give, in bits per second: AC-3's nominal rate, E-AC-3's
/// first frame's size over its samples, DTS's core rate, and PCM's rate times its channels times
/// its depth. `None` for other codecs, and where the header doesn't name one (DTS's open rate, a
/// DTS stream with no core).
pub(crate) fn from_headers(codec: &Codec, frame: Option<&[u8]>, details: &Details) -> Option<u64> {
    match codec {
        Codec::Ac3 | Codec::Eac3 => match ac3::parse_syncframe(frame?).ok()? {
            ac3::SyncFrame::Ac3(f) => Some(u64::from(f.bit_rate) * 1000),
            ac3::SyncFrame::Eac3(f) => {
                let samples = u64::from(f.blocks) * 256;
                let bits = program_size(frame?, f.size).checked_mul(8)?;
                bits.checked_mul(u64::from(f.sample_rate))?
                    .checked_div(samples)
            }
        },
        // ffprobe gives none for DTS with an extension substream (DTS-HD).
        Codec::Dts => match dts::describe(frame?).ok()? {
            dts::DtsFrame {
                core: Some(core),
                substream: None,
            } => core.bit_rate.map(|kbps| u64::from(kbps) * 1000),
            _ => None,
        },
        Codec::Pcm => {
            let Details::Audio(a) = details else {
                return None;
            };
            let bits = u64::from(a.sample_rate?) * u64::from(a.channels?);
            bits.checked_mul(u64::from(a.bit_depth?))
        }
        _ => None,
    }
}

/// The bytes of the E-AC-3 program `data` starts with, whose first frame is `first` bytes: that
/// frame and the dependent substreams' frames after it, which carry more channels of the same
/// samples (ETSI TS 102 366, E.1.3.1.2).
fn program_size(data: &[u8], first: usize) -> u64 {
    let mut size = first;
    while let Some(rest) = data.get(size..).filter(|r| !r.is_empty()) {
        match ac3::parse_syncframe(rest) {
            Ok(ac3::SyncFrame::Eac3(f)) if f.stream_type == 1 && f.size > 0 => {
                size = size.saturating_add(f.size);
            }
            _ => break,
        }
    }
    u64::try_from(size).unwrap_or(u64::MAX)
}

/// Blu-ray LPCM's bit rate: its rate times its channels, an odd count padded to the next even
/// one as Blu-ray stores them, times its depth.
pub(crate) fn blu_ray_lpcm(details: &Details) -> Option<u64> {
    let Details::Audio(a) = details else {
        return None;
    };
    let channels = u64::from(a.channels?).next_multiple_of(2);
    u64::from(a.sample_rate?)
        .checked_mul(channels)?
        .checked_mul(u64::from(a.bit_depth?))
}

/// MPEG audio's first frame's bit rate, in bits per second, as ffprobe gives it for MPEG audio
/// in Matroska and AVI files.
pub(crate) fn mpeg_frame(codec: &Codec, frame: Option<&[u8]>) -> Option<u64> {
    if !matches!(codec, Codec::Mp1 | Codec::Mp2 | Codec::Mp3) {
        return None;
    }
    let header = pieria_mp3::Header::parse(frame?).ok()?;
    Some(u64::from(header.bitrate())).filter(|b| *b > 0)
}

/// `bytes` over `ticks` at `scale` ticks a second, in bits per second, rounded down, or to the
/// nearest where `nearest` says.
pub(crate) fn over(bytes: u128, ticks: u128, scale: u32, nearest: bool) -> Option<u64> {
    let bits = bytes.checked_mul(8)?.checked_mul(u128::from(scale))?;
    let bits = if nearest {
        bits.checked_add(ticks / 2)?
    } else {
        bits
    };
    u64::try_from(bits.checked_div(ticks)?).ok()
}

#[cfg(test)]
mod tests;
