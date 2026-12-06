//! What a stream is encoded as: AC-3 or E-AC-3, the sample rate, the channels, the bit rate
//! and the dialogue level, and the frame sizes those give.

use pieria_core::Error;

use crate::layout::Layout;

/// Which syntax frames are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// AC-3 (ETSI TS 102 366, clauses 4 to 6): bit stream identification 8, a bit rate from
    /// table 4.13.
    Ac3,
    /// E-AC-3 (annex E): independent substream 0 with six blocks per frame, bit stream
    /// identification 16, any bit rate whose frames fit 2048 words.
    Eac3,
}

/// The bit rates AC-3 frames can have, in kbit/s (table 4.13), by half their `frmsizecod`.
pub const AC3_BIT_RATES: [u32; 19] = [
    32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
];

/// The lowest bit rate either kind is encoded at, in bit/s.
pub const MIN_BIT_RATE: u32 = 32_000;

/// The most 16-bit words an E-AC-3 frame holds (`frmsiz` + 1).
const EAC3_MAX_WORDS: u64 = 2048;

/// A stream's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Settings {
    /// AC-3 or E-AC-3.
    pub kind: Kind,
    /// 32000, 44100 or 48000 samples per second.
    pub sample_rate: u32,
    /// The channels, as the audio coding mode and LFE flag give them; the samples come in its
    /// order ([`Layout::locations`]). Dual mono (`acmod` 0) isn't encoded.
    pub layout: Layout,
    /// Bits per second: one of [`AC3_BIT_RATES`] (times 1000) for AC-3; for E-AC-3 any from
    /// [`MIN_BIT_RATE`] up to what 2048-word frames hold (1,024 kbit/s at 48 kHz).
    pub bit_rate: u32,
    /// `dialnorm`: the programme's average dialogue level, 1 to 31 dB below full scale.
    pub dialnorm: u8,
}

impl Settings {
    /// Settings for `kind` at `sample_rate` with `layout`, at the bit rate ffmpeg's encoders
    /// default to for as many channels (96 kbit/s for mono, 192 for stereo, 448 for 5.1) and a
    /// dialogue level of −31 dB, which tells a player to leave the level as it is.
    pub fn new(kind: Kind, sample_rate: u32, layout: Layout) -> Self {
        let bit_rate = match layout.channels() {
            1 => 96_000,
            2 => 192_000,
            3 => 320_000,
            4 => 384_000,
            _ => 448_000,
        };
        Self {
            kind,
            sample_rate,
            layout,
            bit_rate,
            dialnorm: 31,
        }
    }

    /// Refuses settings the syntax can't carry.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let fail = |what| Err(Error::Invalid { at: 0, what });
        if fscod(self.sample_rate).is_none() {
            return fail("a sample rate other than 32, 44.1 or 48 kHz");
        }
        if self.layout.acmod == 0 || self.layout.acmod > 7 {
            return fail("an audio coding mode other than 1 to 7");
        }
        if !(1..=31).contains(&self.dialnorm) {
            return fail("a dialogue level outside 1 to 31");
        }
        match self.kind {
            Kind::Ac3 if self.frmsizecod_base().is_none() => fail("a bit rate AC-3 doesn't have"),
            Kind::Eac3
                if self.bit_rate < MIN_BIT_RATE
                    || self.bits_before(1).div_ceil(16) > EAC3_MAX_WORDS =>
            {
                fail("a bit rate outside what E-AC-3 frames hold")
            }
            _ => Ok(()),
        }
    }

    /// `fscod`.
    pub(crate) fn fscod(&self) -> u8 {
        fscod(self.sample_rate).unwrap_or(0)
    }

    /// Twice the bit rate's place in table 4.13, AC-3's `frmsizecod` without the bit that
    /// pads 44.1 kHz frames.
    pub(crate) fn frmsizecod_base(&self) -> Option<u8> {
        let place = AC3_BIT_RATES
            .iter()
            .position(|&k| u64::from(k) * 1000 == u64::from(self.bit_rate))?;
        Some(2 * place as u8)
    }

    /// The bits the stream holds in its first `frames` frames: the bit rate over their
    /// duration, rounded down.
    fn bits_before(&self, frames: u64) -> u64 {
        frames * 1536 * u64::from(self.bit_rate) / u64::from(self.sample_rate.max(1))
    }

    /// How many 16-bit words frame `index` takes: the words that keep the stream at its bit
    /// rate, which at 44.1 kHz alternate between two sizes, as table 4.13's do.
    pub(crate) fn frame_words(&self, index: u64) -> usize {
        let words = self.bits_before(index + 1) / 16 - self.bits_before(index) / 16;
        words.min(EAC3_MAX_WORDS) as usize
    }

    /// The frame's `frmsizecod` for AC-3: at 44.1 kHz, with its low bit set for the longer of
    /// the bit rate's two sizes.
    pub(crate) fn frmsizecod(&self, index: u64) -> u8 {
        let base = self.frmsizecod_base().unwrap_or(0);
        let shortest = self.bits_before(1) / 16;
        let long = self.sample_rate == 44_100 && self.frame_words(index) as u64 > shortest;
        base | u8::from(long)
    }
}

/// The sample rate code (table 4.1).
fn fscod(rate: u32) -> Option<u8> {
    match rate {
        48_000 => Some(0),
        44_100 => Some(1),
        32_000 => Some(2),
        _ => None,
    }
}
