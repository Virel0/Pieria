//! A block's channels and samples as the output takes them (`docs/observations/pcm-windows.md`):
//! folded down as ffmpeg's `-ac` folds them, scaled so no output passes full scale where the
//! output is 16-bit as ffmpeg scales for integer output, or kept in the order ffmpeg gives a
//! layout's channels (WAVE's); integers as `x / 2^(bits − 1)` in floats, or moved to 16 bits by
//! dropping low bits; floats to 16 bits as the nearest step, halves up, held within 16 bits.

use pieria_audio::Audio;
use pieria_core::Error;
use pieria_core::audio::FloatBlock;
use pieria_downmix::{Downmix, Layout, Levels};
use pieria_probe::speakers::{
    C, CH, CHR, CS, L, LC, LFE1, LFE2, LH, LHR, LHS, LS, LSR, LSS, LW, OH, R, RC, RH, RHR, RHS, RS,
    RSR, RSS, RW,
};

/// What becomes of a stream's channels.
pub(super) struct Shape {
    /// A fold-down, or none to keep every channel.
    downmix: Option<Downmix>,
    /// For each output channel kept, the decoded channel it takes.
    order: Vec<usize>,
    /// The output's channels.
    pub(super) channels: u8,
    /// Integer blocks as floats, planar, reused.
    scratch: Vec<f32>,
    ints: Vec<i32>,
}

impl Shape {
    /// The shape for a stream whose channels feed `speakers` (0 where unknown), folded to
    /// `to` or kept; scaled for 16-bit output where `sixteen` says; the surrounds kept where
    /// ffmpeg puts DTS's, as the side pair, where `dts` says the stream is DTS.
    pub(super) fn new(
        speakers: &[u32],
        to: Option<Layout>,
        sixteen: bool,
        dts: bool,
    ) -> Result<Self, Error> {
        let downmix = to
            .map(|to| Downmix::new(speakers, to, Levels::DEFAULT, sixteen))
            .transpose()?;
        let order = ffmpeg_order_for(speakers, dts);
        let channels = match &downmix {
            Some(d) => d.channels(),
            None => order.len(),
        };
        Ok(Self {
            downmix,
            order,
            channels: u8::try_from(channels).unwrap_or(u8::MAX),
            scratch: Vec::new(),
            ints: Vec::new(),
        })
    }

    /// `audio`'s samples as floats, planar, in the output's channels, into `out`.
    pub(super) fn floats(&mut self, audio: &Audio<'_>, out: &mut Vec<f32>) {
        out.clear();
        let floats = match audio {
            Audio::Float(b) => *b,
            Audio::Int(b) => {
                self.scratch.clear();
                for c in 0..usize::from(b.channels) {
                    self.scratch.extend(b.channel_f32(c).into_iter().flatten());
                }
                FloatBlock {
                    sample_rate: b.sample_rate,
                    channels: b.channels,
                    len: b.len,
                    samples: &self.scratch,
                }
            }
        };
        match &self.downmix {
            Some(d) => d.floats(&floats, out),
            None => {
                for &c in &self.order {
                    out.extend_from_slice(floats.channel(c).unwrap_or_default());
                }
            }
        }
    }

    /// An integer `audio` block's samples as 16-bit samples, interleaved, appended to `out`
    /// as little-endian bytes: folded down in integers as ffmpeg's 16-bit path folds, or kept,
    /// moved to 16 bits by dropping the low bits (or up from fewer). None for a float block.
    pub(super) fn sixteen(&mut self, audio: &Audio<'_>, out: &mut Vec<u8>) -> Option<()> {
        let Audio::Int(b) = audio else {
            return None;
        };
        let (bits, planar): (u8, &[i32]) = match &self.downmix {
            Some(d) => {
                let bits = d.integers(b, &mut self.ints);
                (bits, &self.ints)
            }
            None => {
                self.ints.clear();
                for &c in &self.order {
                    self.ints
                        .extend_from_slice(b.channel(c).unwrap_or_default());
                }
                (b.bits_per_sample, &self.ints)
            }
        };
        let to_16 = |s: i32| -> i16 {
            let s = if bits >= 16 {
                s >> (bits - 16).min(31)
            } else {
                s << (16 - bits)
            };
            s.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
        };
        interleave(planar, usize::from(self.channels), out, |s| {
            to_16(s).to_le_bytes()
        });
        Some(())
    }
}

/// Planar floats of `channels` channels as interleaved little-endian bytes, appended to `out`:
/// `f32` as they are, or 16-bit samples, `x · 32768` to the nearest integer, halves up, held
/// within 16 bits.
pub(super) fn write_floats(planar: &[f32], channels: u8, sixteen: bool, out: &mut Vec<u8>) {
    let channels = usize::from(channels.max(1));
    if sixteen {
        interleave(planar, channels, out, |x| to_16(x).to_le_bytes());
    } else {
        interleave(planar, channels, out, f32::to_le_bytes);
    }
}

/// Planar samples of `channels` channels, each as the `N` bytes `bytes` makes of it, interleaved
/// and appended to `out`. A run of one channel at a time, so that vector units make the bytes.
fn interleave<T: Copy, const N: usize>(
    planar: &[T],
    channels: usize,
    out: &mut Vec<u8>,
    bytes: impl Fn(T) -> [u8; N],
) {
    let len = planar.len() / channels.max(1);
    if len == 0 {
        return;
    }
    let start = out.len();
    out.resize(start + len * channels * N, 0);
    let frames = out.get_mut(start..).unwrap_or_default();
    let mut made = [[0; N]; RUN];
    for (run, frames) in frames.chunks_mut(RUN * channels * N).enumerate() {
        for (c, samples) in planar.chunks_exact(len).enumerate() {
            let samples = samples.get(run * RUN..).unwrap_or_default();
            for (to, &s) in made.iter_mut().zip(samples) {
                *to = bytes(s);
            }
            let places = frames.as_chunks_mut::<N>().0.iter_mut().skip(c);
            for (to, from) in places.step_by(channels).zip(&made) {
                *to = *from;
            }
        }
    }
}

/// How many samples of a channel [`interleave`] takes at a time.
const RUN: usize = 64;

/// A float sample as a 16-bit one, as ffmpeg converts it.
fn to_16(x: f32) -> i16 {
    // Held within 16 bits first: the whole part then fits, and what's left is exact.
    let x = (x * 32768.0).clamp(-32768.0, 32767.0);
    let whole = x as i32;
    let rest = x - whole as f32;
    (whole + i32::from(rest >= 0.5) - i32::from(rest < -0.5)) as i16
}

/// Speakers' places in WAVE's channel mask, which ffmpeg's layouts follow; the wides, height
/// sides and second low-frequency channel where ffmpeg puts them, past WAVE's 18.
const WAVE: [(u32, u32); 23] = [
    (L, 0),
    (R, 1),
    (C, 2),
    (LFE1, 3),
    (LSR, 4),
    (RSR, 5),
    (LC, 6),
    (RC, 7),
    (CS, 8),
    (LSS, 9),
    (RSS, 10),
    (OH, 11),
    (LH, 12),
    (CH, 13),
    (RH, 14),
    (LHR, 15),
    (CHR, 16),
    (RHR, 17),
    (LW, 31),
    (RW, 32),
    (LHS, 33),
    (RHS, 34),
    (LFE2, 35),
];

/// The order ffmpeg gives the channels feeding `speakers`: by their place in WAVE's channel
/// mask, which ffmpeg's layouts follow; a pair named only as surrounds where the back pair goes,
/// or the side pair's where rear surrounds come too. Channels of unknown speakers keep their
/// place after the known ones; with none known, the stream's order stands.
#[cfg(test)]
pub(super) fn ffmpeg_order(speakers: &[u32]) -> Vec<usize> {
    ffmpeg_order_for(speakers, false)
}

/// [`ffmpeg_order`], with the surrounds where the side pair goes whatever comes with them where
/// `side` says: ffmpeg names DTS's surrounds as the side pair in every layout, so its 6.1 puts the
/// centre surround before them (FL FR FC LFE BC SL SR), where AAC's 6.1 puts it after the back
/// pair (`docs/observations/dts-extensions.md`).
pub(super) fn ffmpeg_order_for(speakers: &[u32], side: bool) -> Vec<usize> {
    let rear = side || speakers.iter().any(|&s| s == LSR || s == RSR);
    let rank = |s: u32| -> u32 {
        match s {
            _ if s == LS => {
                if rear {
                    9
                } else {
                    4
                }
            }
            _ if s == RS => {
                if rear {
                    10
                } else {
                    5
                }
            }
            _ => WAVE
                .iter()
                .find(|(speaker, _)| *speaker == s)
                .map_or(64, |(_, rank)| *rank),
        }
    };
    let mut order: Vec<usize> = (0..speakers.len()).collect();
    order.sort_by_key(|&c| rank(speakers.get(c).copied().unwrap_or(0)));
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_become_16_bits_as_ffmpeg_makes_them() {
        let steps = |x: f32| to_16(x / 32768.0);
        assert_eq!(steps(0.5), 1);
        assert_eq!(steps(1.5), 2);
        assert_eq!(steps(-0.5), 0);
        assert_eq!(steps(-1.5), -1);
        assert_eq!(to_16(1.0), 32767);
        assert_eq!(to_16(-1.0), -32768);
        assert_eq!(to_16(1.5), 32767);
        // Worked out in 64 bits, for floats of every size and the ones about each half step.
        let wide = |x: f32| {
            let s = (f64::from(x) * 32768.0 + 0.5).floor();
            s.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
        };
        let every = (0..=u32::MAX).step_by(9973).map(f32::from_bits);
        let halves = (-65_540..=65_540).flat_map(|half: i32| {
            let x = half as f32 / 65_536.0;
            [x.next_down(), x, x.next_up()]
        });
        for x in every.chain(halves) {
            assert_eq!(to_16(x), wide(x), "{x:e}");
        }
    }

    #[test]
    fn samples_interleave_across_runs() {
        for (channels, len) in [(1, 5), (2, 64), (2, 200), (3, 65), (6, 129), (4, 0)] {
            let at = |c: usize, i: usize| (c * 1000 + i) as f32;
            let planar: Vec<f32> = (0..channels)
                .flat_map(|c| (0..len).map(move |i| at(c, i)))
                .collect();
            let mut out = vec![7];
            write_floats(&planar, channels as u8, false, &mut out);
            assert_eq!(out[0], 7);
            let got: Vec<f32> = out[1..]
                .as_chunks()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            let want: Vec<f32> = (0..len)
                .flat_map(|i| (0..channels).map(move |c| at(c, i)))
                .collect();
            assert_eq!(got, want, "{channels} channels of {len}");
        }
    }

    #[test]
    fn channels_come_in_waves_order() {
        // AC-3's 5.1 order (L C R Ls Rs LFE) and 7.1 with rear and side pairs.
        assert_eq!(ffmpeg_order(&[L, C, R, LS, RS, LFE1]), [0, 2, 1, 5, 3, 4]);
        assert_eq!(
            ffmpeg_order(&[L, R, C, LFE1, LSS, RSS, LSR, RSR]),
            [0, 1, 2, 3, 6, 7, 4, 5]
        );
        assert_eq!(
            ffmpeg_order(&[L, R, C, LFE1, LS, RS, LSR, RSR]),
            [0, 1, 2, 3, 6, 7, 4, 5]
        );
        assert_eq!(ffmpeg_order(&[0, 0, 0]), [0, 1, 2]);
        // 6.1: AAC's in ffmpeg's "6.1(back)", FL FR FC LFE BL BR BC; DTS's in its "6.1",
        // FL FR FC LFE BC SL SR, from the same speakers in the decoders' orders.
        let six = [L, C, R, LS, RS, LFE1, CS];
        assert_eq!(ffmpeg_order(&six), [0, 2, 1, 5, 3, 4, 6]);
        assert_eq!(ffmpeg_order_for(&six, true), [0, 2, 1, 5, 6, 3, 4]);
        // DTS-HD's 6.1.1 with an overhead channel: ffmpeg's FL FR FC LFE BC SL SR TC.
        let overhead = [L, C, R, LS, RS, LFE1, CS, OH];
        assert_eq!(ffmpeg_order_for(&overhead, true), [0, 2, 1, 5, 6, 3, 4, 7]);
        assert_eq!(ffmpeg_order(&[0, R, L]), [2, 1, 0]);
    }
}
