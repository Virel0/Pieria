//! What a stream is encoded as: the sample rate, the channels, and a constant or average bit
//! rate or a quality; the elements a frame holds, and the bandwidth those give.

use pieria_core::Error;

use super::psycho::RATES;
use crate::program::Element;

/// The bandwidth by bit rate per channel: (kbit/s, Hz), straight between them, past the last at
/// the last. Near what ffmpeg's and AudioToolbox's AAC encoders keep at the same rates
/// (`docs/observations/aac-encoding.md`).
const BANDWIDTHS: [(f64, f64); 10] = [
    (0.0, 2000.0),
    (8.0, 3000.0),
    (16.0, 5000.0),
    (24.0, 8000.0),
    (32.0, 11_500.0),
    (48.0, 15_500.0),
    (64.0, 17_000.0),
    (80.0, 18_000.0),
    (96.0, 19_300.0),
    (128.0, 22_050.0),
];

/// The bit rate per channel, kbit/s, from which the masks take their bands' full weight.
const FULL_WEIGHT: f64 = 64.0;

/// The bandwidth of the low-frequency channel, Hz.
pub(crate) const LFE_BANDWIDTH: f64 = 120.0;

/// The most bits a frame holds for each channel: the decoder's buffer.
pub(crate) const CHANNEL_BITS: u32 = 6144;

/// The least bit rate per channel taken, bits per second.
const LEAST_PER_CHANNEL: u32 = 8000;

/// The bit rate ffmpeg's AAC encoder takes when given none, for each kind of element: 69 kbit/s a
/// single channel, 128 a pair, 16 a low-frequency channel (`docs/observations/aac-encoding.md`).
const DEFAULT_SINGLE: u32 = 69_000;
const DEFAULT_PAIR: u32 = 128_000;
const DEFAULT_LOW: u32 = 16_000;

/// How the bits are spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rate {
    /// This many bits per second exactly: each frame may take what it needs within the decoder's
    /// buffer, and frames are padded where the buffer would overflow, so that the stream holds
    /// the bit rate to the byte.
    Constant(u32),
    /// This many bits per second at most, the same way as [`Rate::Constant`] but without the
    /// padding: frames that need fewer bits than the buffer keeps take fewer.
    Average(u32),
    /// Each frame at the bits its noise needs at this quality, 0 (best) to 9, within the decoder's
    /// buffer.
    Quality(u8),
}

/// A stream's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Settings {
    /// Samples per second: one of AAC's 13 rates, 7350 to 96000.
    pub sample_rate: u32,
    /// 1, 2, 3 (3.0), 5 (5.0), 6 (5.1) or 8 (7.1), in the order the frames code them: the centre, front
    /// left and right, surround left and right (side pair, then rear pair for 7.1),
    /// then the low-frequency channel; mono and
    /// stereo as they are.
    pub channels: u8,
    /// The bit rate or quality.
    pub rate: Rate,
}

impl Settings {
    /// Settings for `channels` at `sample_rate`, at the average bit rate ffmpeg's AAC encoder
    /// takes when given none: 69 kbit/s for mono, 128 for stereo, and for more channels 69 for
    /// the centre, 128 for each pair and 16 for the low-frequency channel; at most what the
    /// decoder's buffer holds at low sample rates.
    pub fn new(sample_rate: u32, channels: u8) -> Self {
        let mut settings = Self {
            sample_rate,
            channels,
            rate: Rate::Average(0),
        };
        let bits = settings
            .elements()
            .iter()
            .map(|e| match e {
                Element::Single => DEFAULT_SINGLE,
                Element::Pair => DEFAULT_PAIR,
                _ => DEFAULT_LOW,
            })
            .sum::<u32>()
            .min(settings.most_bit_rate());
        settings.rate = Rate::Average(bits);
        settings
    }

    /// Refuses settings the encoder can't make.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let fail = |what| Err(Error::Invalid { at: 0, what });
        if self.rate_index().is_none() {
            return fail("a sample rate AAC doesn't have");
        }
        if self.configuration().is_none() {
            return fail("other than 1, 2, 3, 5, 6 or 8 channels");
        }
        match self.rate {
            Rate::Constant(bits) | Rate::Average(bits)
                if bits < LEAST_PER_CHANNEL * u32::from(self.channels) =>
            {
                fail("a bit rate below 8 kbit/s a channel")
            }
            Rate::Constant(bits) | Rate::Average(bits) if bits > self.most_bit_rate() => {
                fail("a bit rate past what the decoder's buffer holds")
            }
            Rate::Quality(q) if q > 9 => fail("a quality outside 0 to 9"),
            _ => Ok(()),
        }
    }

    /// The highest bit rate the decoder's buffer takes: 6144 bits a channel a frame.
    pub fn most_bit_rate(&self) -> u32 {
        let bits = u64::from(CHANNEL_BITS) * u64::from(self.channels) * u64::from(self.sample_rate);
        u32::try_from(bits / 1024).unwrap_or(u32::MAX)
    }

    /// The sample rate index.
    pub(crate) fn rate_index(&self) -> Option<usize> {
        RATES.iter().position(|&r| r == self.sample_rate)
    }

    /// The three-bit configuration used by ADTS. Apple uses 7 for eight channels.
    pub(crate) fn configuration(&self) -> Option<u8> {
        match self.channels {
            1 | 2 | 3 | 5 | 6 => Some(self.channels),
            8 => Some(7),
            _ => None,
        }
    }

    /// The elements a frame holds, in order.
    pub(crate) fn elements(&self) -> &'static [Element] {
        use Element::{Low, Pair, Single};
        match self.channels {
            1 => &[Single],
            2 => &[Pair],
            3 => &[Single, Pair],
            5 => &[Single, Pair, Pair],
            6 => &[Single, Pair, Pair, Low],
            8 => &[Single, Pair, Pair, Pair, Low],
            _ => &[],
        }
    }

    /// The most bits a frame holds.
    pub(crate) fn most_bits(&self) -> u32 {
        CHANNEL_BITS * u32::from(self.channels)
    }

    /// The highest frequency coded, in hertz: by the bit rate per channel, and for a quality by a
    /// bit rate it stands for; never past 95% of the Nyquist frequency.
    pub(crate) fn bandwidth(&self) -> f64 {
        let per_channel = self.per_channel();
        let width = BANDWIDTHS
            .windows(2)
            .find_map(|pair| match *pair {
                [(k0, w0), (k1, w1)] if per_channel <= k1 => {
                    let t = ((per_channel - k0) / (k1 - k0)).clamp(0.0, 1.0);
                    Some(w0 + t * (w1 - w0))
                }
                _ => None,
            })
            .unwrap_or(22_050.0);
        width.min(0.95 * f64::from(self.sample_rate) / 2.0)
    }

    /// The bit rate per channel, kbit/s, and for a quality a bit rate it stands for.
    fn per_channel(&self) -> f64 {
        match self.rate {
            Rate::Constant(bits) | Rate::Average(bits) => {
                f64::from(bits) / 1000.0 / f64::from(self.channels.max(1))
            }
            Rate::Quality(q) => {
                let nominal = [128.0, 112.0, 96.0, 80.0, 72.0, 64.0, 56.0, 48.0, 40.0, 32.0];
                nominal.get(usize::from(q)).copied().unwrap_or(32.0)
            }
        }
    }

    /// The power of each band's weight that scales its mask, and the share of the noise
    /// offset's rise below Bark 12 that it keeps (`psycho.rs`), at a constant or average bit
    /// rate: the bit rate per channel over [`FULL_WEIGHT`], from 0.5 to 1. Short of bits, the
    /// full weight and rise keep the low bands far under their masks while the higher ones go
    /// coarse or to noise bands, losing the shape in time of loud highs such as a voice's
    /// sibilants. A quality sets its offset from the masks with no bits to share, so it keeps
    /// them whole.
    pub(crate) fn weight_power(&self) -> f32 {
        match self.rate {
            Rate::Constant(_) | Rate::Average(_) => {
                (self.per_channel() / FULL_WEIGHT).clamp(0.5, 1.0) as f32
            }
            Rate::Quality(_) => 1.0,
        }
    }

    /// The bits a frame may take on average: the bit rate's share of frame `index`, so that the
    /// frames so far add up to the bit rate, rounded down.
    pub(crate) fn frame_bits(&self, index: u64) -> u32 {
        let bits = match self.rate {
            Rate::Constant(b) | Rate::Average(b) => u64::from(b),
            Rate::Quality(_) => return self.most_bits(),
        };
        // In 128 bits: a frame number from a far start times 1,024 and the bit rate passes 64.
        let rate = u128::from(self.sample_rate.max(1));
        let upto = |n: u64| u128::from(n) * 1024 * u128::from(bits) / rate;
        u32::try_from(upto(index.saturating_add(1)) - upto(index)).unwrap_or(u32::MAX)
    }

    /// The AudioSpecificConfig: object type 2 (AAC LC), the rate index, the channel
    /// configuration and three zero bits, as Apple's encoder writes it
    /// (`docs/observations/aac-setup-data.md`). For 7.1 use configuration 12,
    /// which explicitly locates the side and rear pairs.
    pub fn audio_specific_config(&self) -> [u8; 2] {
        let index = self.rate_index().unwrap_or(4) as u16;
        let configuration = match self.channels {
            8 => 12,
            _ => u16::from(self.configuration().unwrap_or(2)),
        };
        (2 << 11 | index << 7 | configuration << 3).to_be_bytes()
    }

    /// The ADTS header of a frame of `bytes` bytes (the header's own 7 included), as ffmpeg's
    /// encoder writes it: MPEG-4, no CRC, object type 2, the rate index and configuration, and a
    /// buffer fullness of all ones. For eight channels use configuration 7 only
    /// with players known to interpret it as side and rear pairs. Prefer raw
    /// frames with the explicit configuration 12 in MP4 for other players.
    pub fn adts_header(&self, bytes: usize) -> [u8; 7] {
        let index = self.rate_index().unwrap_or(4) as u64;
        let configuration = u64::from(self.configuration().unwrap_or(2));
        let length = (bytes as u64).min(0x1FFF);
        let fields: [(u64, u32); 13] = [
            (0xFFF, 12),
            (0, 1),
            (0, 2),
            (1, 1),
            (1, 2),
            (index, 4),
            (0, 1),
            (configuration, 3),
            (0, 4),
            (length, 13),
            (0x7FF, 11),
            (0, 2),
            (0, 0),
        ];
        let word = fields.iter().fold(0u64, |w, &(v, n)| w << n | v);
        let bytes = word.to_be_bytes();
        let mut out = [0u8; 7];
        out.copy_from_slice(bytes.get(1..).unwrap_or(&[0; 7]));
        out
    }
}

#[cfg(test)]
mod tests;
