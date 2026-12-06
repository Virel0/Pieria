//! What a stream is encoded as: the sample rate, the channels and how stereo is coded, and a
//! constant bit rate or a quality; and the frame sizes those give.

use pieria_core::Error;

use crate::header::{BITRATES, RATES};

/// The bandwidth by bit rate per channel: (kbit/s, Hz), straight between them, 20 kHz above.
const BANDWIDTHS: [(f64, f64); 10] = [
    (0.0, 2000.0),
    (16.0, 5500.0),
    (24.0, 7500.0),
    (32.0, 10_000.0),
    (48.0, 14_000.0),
    (64.0, 16_500.0),
    (80.0, 17_500.0),
    (96.0, 18_600.0),
    (128.0, 19_500.0),
    (160.0, 20_000.0),
];

/// How two channels are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stereo {
    /// Left and right in every frame (mode 0).
    LeftRight,
    /// Joint stereo (mode 1): each frame chooses left and right or mid and side, whichever its
    /// masking thresholds say costs fewer bits.
    Joint,
}

/// How the bits are spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rate {
    /// Every frame at this many bits per second, one of the version's bit rates: 32 to 320
    /// kbit/s at 32, 44.1 and 48 kHz, 8 to 160 at the lower rates.
    Constant(u32),
    /// Each frame at the lowest bit rate that holds the noise its masking allows at this quality,
    /// 0 (best) to 9.
    Quality(u8),
}

/// A stream's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Settings {
    /// Samples per second: 32000, 44100 or 48000 (MPEG-1), 16000, 22050 or 24000 (MPEG-2), or
    /// 8000, 11025 or 12000 (MPEG-2.5).
    pub sample_rate: u32,
    /// 1 or 2.
    pub channels: u8,
    /// How two channels are coded; mono ignores it.
    pub stereo: Stereo,
    /// The bit rate or quality.
    pub rate: Rate,
}

impl Settings {
    /// Settings for `channels` at `sample_rate`: joint stereo, at the constant bit rate ffmpeg's
    /// LAME encoder takes when given none: 128 kbit/s for stereo and 64 for mono at MPEG-1's
    /// rates, 64 and 32 at MPEG-2's, 24 and 8 at MPEG-2.5's.
    pub fn new(sample_rate: u32, channels: u8) -> Self {
        let mut settings = Self {
            sample_rate,
            channels,
            stereo: Stereo::Joint,
            rate: Rate::Constant(0),
        };
        let kbps = match (settings.version(), channels) {
            (0, 1) => 64,
            (0, _) => 128,
            (1, 1) => 32,
            (1, _) => 64,
            (_, 1) => 8,
            _ => 24,
        };
        settings.rate = Rate::Constant(kbps * 1000);
        settings
    }

    /// Refuses settings the syntax can't carry.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let fail = |what| Err(Error::Invalid { at: 0, what });
        if self.rate_index().is_none() {
            return fail("a sample rate MP3 doesn't have");
        }
        if !(1..=2).contains(&self.channels) {
            return fail("other than one or two channels");
        }
        match self.rate {
            Rate::Constant(bits) if self.bitrate_index(bits).is_none() => {
                fail("a bit rate MP3 doesn't have at this sample rate")
            }
            Rate::Quality(q) if q > 9 => fail("a quality outside 0 to 9"),
            _ => Ok(()),
        }
    }

    /// The MPEG version: 0 for MPEG-1, 1 for MPEG-2, 2 for MPEG-2.5.
    pub(crate) fn version(&self) -> usize {
        match self.sample_rate {
            32_000..=48_000 => 0,
            16_000..=24_000 => 1,
            _ => 2,
        }
    }

    /// Whether frames have one granule (MPEG-2 and 2.5).
    pub(crate) fn lsf(&self) -> bool {
        self.version() != 0
    }

    /// Granules a frame.
    pub(crate) fn granules(&self) -> usize {
        if self.lsf() { 1 } else { 2 }
    }

    /// The constant bit rates the settings' sample rate takes, in bits per second.
    pub fn bit_rates(&self) -> impl Iterator<Item = u32> + use<> {
        let list = BITRATES
            .get(usize::from(self.lsf()))
            .copied()
            .unwrap_or_default();
        list.into_iter().skip(1).map(|k| u32::from(k) * 1000)
    }

    /// Samples per channel a frame holds.
    pub fn frame_samples(&self) -> usize {
        576 * self.granules()
    }

    /// The sample rate index of the header.
    pub(crate) fn rate_index(&self) -> Option<u8> {
        let base = self.sample_rate << self.version();
        RATES.iter().position(|&r| r == base).map(|i| i as u8)
    }

    /// The place of the sample rate in the measured tables.
    pub(crate) fn rate_table(&self) -> usize {
        3 * self.version() + usize::from(self.rate_index().unwrap_or(0))
    }

    /// The bit rate index of `bits` per second at this version.
    pub(crate) fn bitrate_index(&self, bits: u32) -> Option<u8> {
        let list = BITRATES.get(usize::from(self.lsf()))?;
        list.iter()
            .skip(1)
            .position(|&k| u32::from(k) * 1000 == bits)
            .map(|i| i as u8 + 1)
    }

    /// Bits per second of bit rate index `index`.
    pub(crate) fn bitrate(&self, index: u8) -> u32 {
        let list = BITRATES.get(usize::from(self.lsf()));
        let kbps = list.and_then(|l| l.get(usize::from(index))).copied();
        u32::from(kbps.unwrap_or(0)) * 1000
    }

    /// Bytes a frame of bit rate index `index` holds without padding.
    pub(crate) fn frame_bytes(&self, index: u8) -> usize {
        let per = if self.lsf() { 72 } else { 144 };
        (per * u64::from(self.bitrate(index)) / u64::from(self.sample_rate.max(1))) as usize
    }

    /// Whether frame `frame` of a constant bit rate stream at index `index` is padded: those
    /// that keep the bytes so far at the bit rate, rounded down.
    pub(crate) fn padded(&self, index: u8, frame: u64) -> bool {
        let per = if self.lsf() { 72 } else { 144 };
        let bytes =
            |n: u64| n * per * u64::from(self.bitrate(index)) / u64::from(self.sample_rate.max(1));
        bytes(frame + 1) - bytes(frame) > self.frame_bytes(index) as u64
    }

    /// The side information's bytes.
    pub(crate) fn side_bytes(&self) -> usize {
        match (self.lsf(), self.channels) {
            (false, 1) => 17,
            (false, _) => 32,
            (true, 1) => 9,
            (true, _) => 17,
        }
    }

    /// The highest frequency coded, in hertz: by the bit rate per channel, as LAME's
    /// bandwidths at the same rates measure (`docs/observations/mp3-encoding.md`), and for a
    /// quality by a bit rate it stands for; never past 95% of the Nyquist frequency.
    pub(crate) fn bandwidth(&self) -> f64 {
        let per_channel = match self.rate {
            Rate::Constant(bits) => f64::from(bits) / 1000.0 / f64::from(self.channels.max(1)),
            Rate::Quality(q) => {
                let nominal = [160.0, 128.0, 96.0, 88.0, 80.0, 72.0, 64.0, 56.0, 48.0, 40.0];
                nominal.get(usize::from(q)).copied().unwrap_or(40.0)
            }
        };
        let width = BANDWIDTHS
            .windows(2)
            .find_map(|pair| match *pair {
                [(k0, w0), (k1, w1)] if per_channel <= k1 => {
                    let t = ((per_channel - k0) / (k1 - k0)).clamp(0.0, 1.0);
                    Some(w0 + t * (w1 - w0))
                }
                _ => None,
            })
            .unwrap_or(20_000.0);
        width.min(0.95 * f64::from(self.sample_rate) / 2.0)
    }

    /// The most bytes `main_data_begin` reaches back.
    pub(crate) fn reach(&self) -> usize {
        if self.lsf() { 255 } else { 511 }
    }
}
