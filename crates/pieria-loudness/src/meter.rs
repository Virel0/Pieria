//! The meter: a stream's audio, a block at a time, through `ebur128`, and the short-term
//! loudness every 100 ms for the loudness range.

use ebur128::{Channel, EbuR128, Mode};
use pieria_core::audio::{Block, FloatBlock};
use pieria_core::{Error, Limit, Limits};

use crate::peak::TruePeak;
use crate::range::ShortTerm;

/// The most channels a meter takes, as many as `ebur128` measures.
pub const MAX_CHANNELS: usize = 64;

/// The lowest and highest sample rates a meter takes: `ebur128`'s highest, and its lowest but
/// 16 and 17 Hz, where the 400 ms it keeps rounds to fewer samples than a gating block needs and
/// it panics.
const RATES: std::ops::RangeInclusive<u32> = 18..=2_822_400;

/// Tenths of a second of filtered audio `ebur128` keeps for every channel as `f64`s: the 400 ms
/// of a gating block.
const WINDOW_TENTHS: u64 = 4;

/// The 100 ms steps a short-term window spans.
const WINDOW_STEPS: usize = 30;

/// BS.1770's offset between a block's mean square and its loudness, in dB.
const OFFSET: f64 = -0.691;

/// Float samples must stay below this, 2^16 or 96 dB over full scale: far past anything a float
/// file holds, and far below what would overflow the true-peak filter's `f32`s.
const MAX_FLOAT: f32 = 65_536.0;

/// How a channel counts toward loudness. BS.1770-4 weighs each channel's power by where its
/// speaker stands; these are the weights ffmpeg's `ebur128` filter gives
/// (`docs/observations/loudness-range.md`), which every peak ignores: a peak is a peak in any
/// channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Left, right, centre, or the one channel of mono: weight 1.
    Front,
    /// A side, back or back-centre surround: weight 1.41.
    Surround,
    /// The low-frequency effects channel, which BS.1770 leaves out.
    Excluded,
}

/// The roles of `channels` channels in the order FLAC (RFC 9639, section 9.1.3), WAV and Vorbis
/// give them when nothing else is said: front left, right, centre, LFE, then the surrounds. Nine
/// channels or more have no default order, so all of them count as front channels.
pub fn standard_roles(channels: u8) -> Vec<Role> {
    use Role::{Excluded as Lfe, Front as F, Surround as S};
    let roles: &[Role] = match channels {
        0 => &[],
        1 => &[F],
        2 => &[F, F],
        3 => &[F, F, F],
        4 => &[F, F, S, S],
        5 => &[F, F, F, S, S],
        6 => &[F, F, F, Lfe, S, S],
        7 => &[F, F, F, Lfe, S, S, S],
        8 => &[F, F, F, Lfe, S, S, S, S],
        _ => return vec![F; usize::from(channels)],
    };
    roles.to_vec()
}

/// What a meter measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Integrated loudness in LUFS, gated as BS.1770-4 says. None when no 400 ms block passed the
    /// gates: less than 400 ms of audio, or nothing louder than −70 LUFS, where ffmpeg prints
    /// −70.
    pub integrated: Option<f64>,
    /// Loudness range in LU, by EBU Tech 3342. None with less than 3 s of audio or no short-term
    /// loudness above −70 LUFS, where ffmpeg prints 0.
    pub range: Option<f64>,
    /// True peak in dBTP, the highest of every channel's, LFE included, by BS.1770's Annex 2
    /// with a longer filter than its example: the samples oversampled to 192 kHz or more (twice
    /// at 96 kHz and above), and never below the sample peak. None for digital silence.
    pub true_peak: Option<f64>,
    /// Sample peak in dBFS, the highest of every channel's. None for digital silence.
    pub sample_peak: Option<f64>,
    /// Samples per channel measured.
    pub samples: u64,
}

/// Measures one stream's loudness, a block at a time.
pub struct Meter {
    meter: EbuR128,
    peaks: TruePeak,
    short_term: ShortTerm,
    /// The energy of each of the last 30 steps of 100 ms, the newest at `steps % 30`: their mean
    /// is the short-term loudness's, without summing 3 s of samples every 100 ms.
    steps: [f64; WINDOW_STEPS],
    sample_rate: u32,
    channels: u8,
    /// Samples per channel in 100 ms, as `ebur128` rounds them: it measures every 100 ms of
    /// samples from the start.
    step: u64,
    /// Samples per channel taken so far.
    samples: u64,
    /// The most 100 ms steps the limits allow, as `ebur128` keeps an `f64` for each.
    max_steps: u64,
    /// Integer blocks as floats, reused.
    scratch: Vec<f32>,
}

impl std::fmt::Debug for Meter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Meter")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("samples", &self.samples)
            .finish_non_exhaustive()
    }
}

impl Meter {
    /// A meter for audio at `sample_rate` Hz whose channels count as `roles` say, one role per
    /// channel, within `limits`: the 400 ms of filtered audio it keeps take 3.2 bytes per
    /// channel and sample per second, and it keeps 8 bytes for every 100 ms measured. Fails as unsupported
    /// with no channels or more than [`MAX_CHANNELS`], or a sample rate below 18 Hz or above
    /// 2,822,400 Hz.
    pub fn new(sample_rate: u32, roles: &[Role], limits: &Limits) -> Result<Self, Error> {
        let channels = u8::try_from(roles.len())
            .ok()
            .filter(|&c| c > 0 && usize::from(c) <= MAX_CHANNELS)
            .ok_or(unsupported("a channel count the meter doesn't take"))?;
        if !RATES.contains(&sample_rate) {
            return Err(unsupported("a sample rate the meter doesn't take"));
        }
        let window = u64::from(sample_rate) * WINDOW_TENTHS / 10 * u64::from(channels) * 8;
        limits.allocation(window, 0)?;
        let mode = Mode::I | Mode::SAMPLE_PEAK;
        let mut meter = EbuR128::new(u32::from(channels), sample_rate, mode)
            .map_err(|_| unsupported("a layout the meter doesn't take"))?;
        let map: Vec<Channel> = roles.iter().map(|&role| channel(role)).collect();
        meter
            .set_channel_map(&map)
            .map_err(|_| unsupported("a layout the meter doesn't take"))?;
        Ok(Self {
            meter,
            peaks: TruePeak::new(sample_rate, roles.len()),
            short_term: ShortTerm::new(),
            steps: [0.0; WINDOW_STEPS],
            sample_rate,
            channels,
            step: (u64::from(sample_rate) + 5) / 10,
            samples: 0,
            max_steps: limits.max_elements,
            scratch: Vec::new(),
        })
    }

    /// Measures an integer block, at the meter's rate and channel count.
    pub fn add(&mut self, block: &Block<'_>) -> Result<(), Error> {
        self.check(block.sample_rate, block.channels, block.len)?;
        let channels = usize::from(block.channels);
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        for c in 0..channels {
            let samples = block.channel_f32(c).ok_or(self.short_block())?;
            scratch.extend(samples);
        }
        let result = self.feed(&scratch, block.len);
        self.scratch = scratch;
        result
    }

    /// Measures a float block, at the meter's rate and channel count. A sample that isn't a
    /// finite number, or is 96 dB or more over full scale, is refused, as no loudness can be
    /// worked out from it.
    pub fn add_float(&mut self, block: &FloatBlock<'_>) -> Result<(), Error> {
        self.check(block.sample_rate, block.channels, block.len)?;
        let count = block.len.checked_mul(usize::from(block.channels));
        let samples = count
            .and_then(|n| block.samples.get(..n))
            .ok_or(self.short_block())?;
        if !samples.iter().all(|s| s.abs() < MAX_FLOAT) {
            return Err(Error::Invalid {
                at: self.samples,
                what: "a sample that isn't a number or is 96 dB over full scale",
            });
        }
        self.feed(samples, block.len)
    }

    /// What the meter has measured so far.
    pub fn loudness(&self) -> Loudness {
        let peak = |of: fn(&EbuR128, u32) -> Result<f64, ebur128::Error>| {
            let highest = (0..u32::from(self.channels))
                .filter_map(|c| of(&self.meter, c).ok())
                .fold(0.0, f64::max);
            decibels(highest)
        };
        Loudness {
            integrated: self.meter.loudness_global().ok().filter(|l| l.is_finite()),
            range: self.short_term.range(),
            true_peak: decibels(self.peaks.peak()),
            sample_peak: peak(EbuR128::sample_peak),
            samples: self.samples,
        }
    }

    /// What `meters` measured as one, as if their audio had been played one after another
    /// (ReplayGain's album loudness): the integrated loudness gated over every 400 ms block of
    /// them all, the loudness range over every short-term value, the highest peaks, and the
    /// samples added up. Joins aren't measured: no block spans two streams.
    pub fn album<'a>(meters: impl IntoIterator<Item = &'a Meter>) -> Loudness {
        let meters: Vec<&Meter> = meters.into_iter().collect();
        let integrated = EbuR128::loudness_global_multiple(meters.iter().map(|m| &m.meter))
            .ok()
            .filter(|l| l.is_finite());
        let mut short_term = ShortTerm::new();
        for meter in &meters {
            short_term.merge(&meter.short_term);
        }
        let each: Vec<Loudness> = meters.iter().map(|m| m.loudness()).collect();
        let highest = |of: fn(&Loudness) -> Option<f64>| {
            each.iter()
                .filter_map(of)
                .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))))
        };
        Loudness {
            integrated,
            range: short_term.range(),
            true_peak: highest(|l| l.true_peak),
            sample_peak: highest(|l| l.sample_peak),
            samples: each.iter().map(|l| l.samples).sum(),
        }
    }

    /// Refuses a block at another rate or channel count, or past the limits.
    fn check(&self, sample_rate: u32, channels: u8, len: usize) -> Result<(), Error> {
        if sample_rate != self.sample_rate || channels != self.channels {
            return Err(Error::Invalid {
                at: self.samples,
                what: "a block whose sample rate or channels differ from the meter's",
            });
        }
        let after = self.samples.saturating_add(len as u64);
        if after / self.step > self.max_steps {
            return Err(Error::TooLarge {
                at: self.samples,
                limit: Limit::Elements,
            });
        }
        Ok(())
    }

    fn short_block(&self) -> Error {
        Error::Invalid {
            at: self.samples,
            what: "a block with fewer samples than it says",
        }
    }

    /// Measures `len` samples per channel of planar `samples`, cut at every 100 ms from the
    /// start so the short-term loudness can be read there.
    fn feed(&mut self, samples: &[f32], len: usize) -> Result<(), Error> {
        let channels = usize::from(self.channels);
        self.peaks.add(samples, len);
        let mut done = 0;
        while done < len {
            let into = (self.samples % self.step) as usize;
            let take = (self.step as usize - into).min(len - done);
            let mut parts: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
            for (c, part) in parts.iter_mut().take(channels).enumerate() {
                let start = c * len + done;
                *part = samples.get(start..start + take).ok_or(self.short_block())?;
            }
            let parts = parts.get(..channels).unwrap_or_default();
            self.meter
                .add_frames_planar_f32(parts)
                .map_err(|_| self.short_block())?;
            done += take;
            self.samples += take as u64;
            if self.samples.is_multiple_of(self.step) {
                self.step_done();
            }
        }
        Ok(())
    }
}

impl Meter {
    /// Keeps the energy of the 100 ms just measured and, from the first full 3 s on, the
    /// short-term loudness for the range: the mean of the last 30 steps' energies.
    fn step_done(&mut self) {
        let Ok(lufs) = self.meter.loudness_window(100) else {
            return;
        };
        let steps = self.samples / self.step;
        let slot = (steps % WINDOW_STEPS as u64) as usize;
        if let Some(energy) = self.steps.get_mut(slot) {
            *energy = 10f64.powf((lufs - OFFSET) / 10.0);
        }
        if steps >= WINDOW_STEPS as u64 {
            let mean = self.steps.iter().sum::<f64>() / WINDOW_STEPS as f64;
            self.short_term.add(10.0 * mean.log10() + OFFSET);
        }
    }
}

/// The `ebur128` channel that weighs as `role` says.
fn channel(role: Role) -> Channel {
    match role {
        Role::Front => Channel::Center,
        Role::Surround => Channel::LeftSurround,
        Role::Excluded => Channel::Unused,
    }
}

/// A linear peak in decibels; None for 0 or anything that isn't a number.
fn decibels(linear: f64) -> Option<f64> {
    (linear > 0.0 && linear.is_finite()).then(|| 20.0 * linear.log10())
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
