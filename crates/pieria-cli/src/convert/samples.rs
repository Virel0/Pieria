//! Decoded audio as the lossless encoders take it.
//!
//! ALAC: integers of 16, 24 or 32 bits, in the channel order Apple's cookie description gives
//! for the count, as ffmpeg's encoder is fed (`docs/observations/m4a-writing.md`): integers of
//! up to 16 bits as 16-bit samples, of 17 to 24 as 24-bit ones, each moved up to the top of its
//! new width; 32-bit integers kept whole; floats as 24-bit samples, each `x · 2^31` rounded to
//! the nearest integer (halves to even), held within 32 bits, then shifted down by 8.
//!
//! FLAC: the same but for integers wider than 24 bits, which it takes as 24.

use pieria_audio::{Audio, alac_order};
use pieria_core::Error;
use pieria_probe::speakers::{C, CS, L, LFE1, LS, LSR, LSS, R, RS, RSR, RSS};

use crate::{Failure, failure};

/// What the stream is, as ALAC or FLAC will hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u8,
    /// The codec's bit depth.
    pub(crate) depth: u8,
    /// How far each integer moves up (or down, negative), or None for floats.
    shift: Option<i32>,
    /// For each of the codec's channels in turn, the decoded channel it takes.
    order: Vec<usize>,
}

impl Shape {
    /// The shape in ALAC of the stream `audio` comes from, whose channels feed `speakers`.
    pub(crate) fn of(audio: &Audio<'_>, speakers: &[u32]) -> Result<Self, Failure> {
        let (sample_rate, channels, bits) = described(audio);
        let depth = match bits {
            Some(0..=16) => 16,
            Some(17..=24) | None => 24,
            Some(_) => 32,
        };
        Ok(Self {
            sample_rate,
            channels,
            depth,
            shift: bits.map(|b| i32::from(depth) - i32::from(b)),
            order: order(channels, speakers)?,
        })
    }

    /// The same in FLAC, as ffmpeg's encoder takes samples: up to 16 bits as 16, wider ones and
    /// floats as 24.
    pub(crate) fn flac(audio: &Audio<'_>, speakers: &[u32]) -> Result<Self, Failure> {
        let (sample_rate, channels, bits) = described(audio);
        let depth = match bits {
            Some(0..=16) => 16,
            Some(_) | None => 24,
        };
        Ok(Self {
            sample_rate,
            channels,
            depth,
            shift: bits.map(|b| i32::from(depth) - i32::from(b)),
            order: flac_order(channels, speakers)?,
        })
    }
}

/// `audio`'s sample rate, channels and bits per sample, none for floats.
fn described(audio: &Audio<'_>) -> (u32, u8, Option<u8>) {
    match audio {
        Audio::Int(b) => (b.sample_rate, b.channels, Some(b.bits_per_sample)),
        Audio::Float(b) => (b.sample_rate, b.channels, None),
    }
}

/// Where each of ALAC's channels comes from, found by speaker, ALAC's surround pair taking
/// the source's one pair of surrounds, at the side or the back, as ffmpeg's encoder takes them.
/// Where the speakers aren't known, they are those ffmpeg assumes for the count: in order for
/// one or two channels, then 4.0, 5.0, 5.1 and 6.1 as WAVE orders them; ffmpeg mixes other
/// counts into other speakers, which Pieria doesn't.
fn order(channels: u8, speakers: &[u32]) -> Result<Vec<usize>, Failure> {
    let unknown = speakers.iter().all(|&s| s == 0);
    if channels <= 2 && unknown {
        return Ok((0..usize::from(channels)).collect());
    }
    let assumed: &[u32] = match channels {
        4 => &[L, R, C, CS],
        5 => &[L, R, C, LS, RS],
        6 => &[L, R, C, LFE1, LS, RS],
        7 => &[L, R, C, LFE1, CS, LSS, RSS],
        _ => &[],
    };
    let speakers = if unknown { assumed } else { speakers };
    let refuse = |what| failure(Error::Unsupported { at: 0, what });
    let wanted = alac_order(channels).ok_or_else(|| refuse("ALAC with more than 8 channels"))?;
    wanted
        .iter()
        .map(|&w| {
            let takes: &[u32] = match w {
                LS => &[LS, LSS, LSR],
                RS => &[RS, RSS, RSR],
                _ => &[w],
            };
            speakers.iter().position(|s| takes.contains(s))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| refuse("channels other than the speakers ALAC holds for their count"))
}

/// For each of FLAC's channels, the decoded channel it takes: FLAC's order for the count
/// (RFC 9639, 9.1.3), its surround pair taking the source's one pair at the side or the back,
/// as ALAC's does. Channels whose speakers aren't known go in order, as the layout FLAC assumes
/// for their count. Others are refused, so the host can run ffmpeg, which marks the layout.
fn flac_order(channels: u8, speakers: &[u32]) -> Result<Vec<usize>, Failure> {
    let refuse = |what| failure(Error::Unsupported { at: 0, what });
    if channels <= 2 || speakers.iter().all(|&s| s == 0) {
        return Ok((0..usize::from(channels)).collect());
    }
    let wanted: &[u32] = match channels {
        3 => &[L, R, C],
        4 => &[L, R, LS, RS],
        5 => &[L, R, C, LS, RS],
        6 => &[L, R, C, LFE1, LS, RS],
        7 => &[L, R, C, LFE1, CS, LSS, RSS],
        8 => &[L, R, C, LFE1, LSR, RSR, LSS, RSS],
        _ => return Err(refuse("FLAC with more than 8 channels")),
    };
    let surrounds = channels <= 6;
    wanted
        .iter()
        .map(|&w| {
            let takes: &[u32] = match w {
                LS if surrounds => &[LS, LSS, LSR],
                RS if surrounds => &[RS, RSS, RSR],
                _ => &[w],
            };
            speakers.iter().position(|s| takes.contains(s))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| refuse("channels other than the speakers FLAC assumes for their count"))
}

/// Writes `audio` into `out` as `shape` says, planar in the codec's order.
pub(crate) fn convert(audio: &Audio<'_>, shape: &Shape, out: &mut Vec<i32>) {
    out.clear();
    for &from in &shape.order {
        match (audio, shape.shift) {
            (Audio::Int(b), Some(shift)) => {
                let channel = b.channel(from).unwrap_or_default();
                out.extend(channel.iter().map(|&s| match shift {
                    0.. => s << shift,
                    _ => s >> -shift,
                }));
            }
            (Audio::Float(b), None) => {
                let channel = b.channel(from).unwrap_or_default();
                out.extend(channel.iter().map(|&x| from_float(x)));
            }
            // The shape comes from the block, so the two always agree.
            _ => {}
        }
    }
}

/// A float sample as a 24-bit one, as ffmpeg's conversion for its ALAC encoder gives it.
fn from_float(x: f32) -> i32 {
    // Adding and taking away 1.5 · 2^52 rounds a double below 2^51 to the nearest integer,
    // halves to even, in two additions, where a rounding call is slow on older processors.
    const ROUND: f64 = 6_755_399_441_055_744.0;
    let wide = (f64::from(x) * 2_147_483_648.0).clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    (((wide + ROUND) - ROUND) as i32) >> 8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_become_24_bits_as_ffmpeg_makes_them() {
        assert_eq!(from_float(0.0), 0);
        assert_eq!(from_float(1.0), 8_388_607);
        assert_eq!(from_float(-1.0), -8_388_608);
        assert_eq!(from_float(1.5), 8_388_607);
        assert_eq!(from_float(-0.5), -4_194_304);
        // Below a 24-bit step, the shift rounds down.
        assert_eq!(from_float(-1.0 / 16_777_216.0), -1);
        assert_eq!(from_float(1.0 / 16_777_216.0), 0);
    }
}
