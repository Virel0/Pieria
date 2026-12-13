//! Decoded audio as ALAC takes it: integers of 16, 24 or 32 bits, in the channel order Apple's
//! cookie description gives for the count, as ffmpeg's encoder is fed
//! (`docs/observations/m4a-writing.md`): integers of up to 16 bits as 16-bit samples, of 17 to
//! 24 as 24-bit ones, each moved up to the top of its new width; 32-bit integers kept whole;
//! floats as 24-bit samples, each `x · 2^31` rounded to the nearest integer (halves to even),
//! held within 32 bits, then shifted down by 8.

use pieria_audio::{Audio, alac_order};
use pieria_probe::speakers::{C, CS, L, LFE1, LS, LSR, LSS, R, RS, RSR, RSS};

use crate::Failure;

/// What the stream is, as ALAC will hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) sample_rate: u32,
    pub(super) channels: u8,
    /// ALAC's bit depth.
    pub(super) depth: u8,
    /// How far each integer moves up, or None for floats.
    up: Option<u32>,
    /// For each of ALAC's channels in turn, the decoded channel it takes.
    order: Vec<usize>,
}

impl Shape {
    /// The shape of the stream `audio` comes from, whose channels feed `speakers`.
    pub(super) fn of(audio: &Audio<'_>, speakers: &[u32]) -> Result<Self, Failure> {
        let (sample_rate, channels, bits, float) = match audio {
            Audio::Int(b) => (b.sample_rate, b.channels, b.bits_per_sample, false),
            Audio::Float(b) => (b.sample_rate, b.channels, 32, true),
        };
        let (depth, up) = match (float, bits) {
            (true, _) => (24, None),
            (false, 0..=16) => (16, Some(16 - u32::from(bits))),
            (false, 17..=24) => (24, Some(24 - u32::from(bits))),
            (false, _) => (32, Some(0)),
        };
        Ok(Self {
            sample_rate,
            channels,
            depth,
            up,
            order: order(channels, speakers)?,
        })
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
    let refuse = |what| crate::failure(pieria_core::Error::Unsupported { at: 0, what });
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

/// Writes `audio` into `out` as `shape` says, planar in ALAC's order.
pub(super) fn convert(audio: &Audio<'_>, shape: &Shape, out: &mut Vec<i32>) {
    out.clear();
    for &from in &shape.order {
        match (audio, shape.up) {
            (Audio::Int(b), Some(up)) => {
                let channel = b.channel(from).unwrap_or_default();
                out.extend(channel.iter().map(|&s| s << up));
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
pub(super) fn from_float(x: f32) -> i32 {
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
