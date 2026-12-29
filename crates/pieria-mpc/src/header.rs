// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! What the headers say: stream version 7's, 21 bytes of bits after the marker, and version 8's
//! stream header and replay gain packets.

use pieria_bits::crc32_ieee;
use pieria_core::Error;

use crate::bits::Bits;
use crate::frame::{BANDS, FRAME};

/// Samples the filter bank gives before the first of the sound.
pub(crate) const DELAY: u64 = 481;
/// The loudness, in decibels, that a gain is counted from.
const REFERENCE: f32 = 64.82;

/// The replay gain a file states: how much louder to play it, in decibels, and the loudest
/// sample, 1 being full scale. Each is `None` where the file leaves it out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Gain {
    /// For the track by itself, in decibels.
    pub track: Option<f32>,
    /// The track's loudest sample.
    pub track_peak: Option<f32>,
    /// For the album it's from, in decibels.
    pub album: Option<f32>,
    /// The album's loudest sample.
    pub album_peak: Option<f32>,
}

/// What a file's headers say of its sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Info {
    /// The stream's version, 7 or 8.
    pub version: u8,
    /// Samples per second.
    pub sample_rate: u32,
    /// 1 or 2.
    pub channels: u8,
    /// Samples per channel, what the encoder added left out; `None` where the file doesn't say.
    pub samples: Option<u64>,
    /// The replay gain.
    pub gain: Gain,
    /// Samples before the sound's first that the encoder says to leave out, past the filter
    /// bank's.
    pub(crate) silence: u64,
    /// The highest band with samples.
    pub(crate) max_band: usize,
    /// Whether bands may be coded as mid and side.
    pub(crate) mid_side: bool,
    /// Frames to a packet (version 8).
    pub(crate) packet_frames: u64,
    /// Frames of the file, and whether the last says how many of its samples count (version 7).
    pub(crate) frames: u64,
    pub(crate) gapless: bool,
}

/// How many bits version 7's header takes.
pub(crate) const HEADER_7: u64 = 168;

impl Info {
    /// Reads version 7's header, `data` being the words after its marker.
    pub(crate) fn sv7(data: &[u8], at: u64) -> Result<Self, Error> {
        let mut bits = Bits::new(data);
        let frames = u64::from(bits.read(32));
        // Intensity stereo, which no decoder reads.
        bits.read(1);
        let mid_side = bits.read(1) == 1;
        let max_band = bits.read(6) as usize;
        // The encoder's profile, and a field of unknown use.
        bits.read(6);
        let rate = bits.read(2);
        // The estimated peak.
        bits.read(16);
        let mut gain = || {
            let level = bits.read(16) as u16;
            let decibels = f32::from(level.cast_signed()) / 100.0;
            let peak = bits.read(16) as f32 / 32768.0;
            (
                // Out of the range of version 8's field, a gain counts as none.
                (level != 0 && (REFERENCE - 256.0..=REFERENCE).contains(&decibels))
                    .then_some(decibels),
                (peak != 0.0).then_some(peak),
            )
        };
        let ((track, track_peak), (album, album_peak)) = (gain(), gain());
        let gapless = bits.read(1) == 1;
        let last = u64::from(bits.read(11));
        if last > FRAME as u64 {
            return Err(Error::Invalid {
                at,
                what: "a Musepack file's last frame, longer than a frame",
            });
        }
        let all = frames * FRAME as u64;
        let end = match (gapless, last) {
            (true, 0) => 0,
            (true, last) => FRAME as u64 - last,
            (false, _) => DELAY,
        };
        Self {
            version: 7,
            sample_rate: sample_rate(rate, at)?,
            channels: 2,
            samples: Some(all.saturating_sub(end)),
            gain: Gain {
                track,
                track_peak,
                album,
                album_peak,
            },
            silence: 0,
            max_band,
            mid_side,
            packet_frames: 1,
            frames,
            gapless,
        }
        .checked(at)
    }

    /// Reads version 8's stream header packet, `data` being what is after its size.
    pub(crate) fn sv8(data: &[u8], at: u64) -> Result<Self, Error> {
        let mut bits = Bits::new(data);
        let crc = bits.read(32);
        if data.get(4..).is_none_or(|rest| crc32_ieee(rest) != crc) {
            return Err(Error::Invalid {
                at,
                what: "a Musepack stream header, which doesn't match its checksum",
            });
        }
        if bits.read(8) != 8 {
            return Err(Error::Unsupported {
                at,
                what: "a Musepack stream version other than 7 and 8",
            });
        }
        let sizes = (varint(&mut bits), varint(&mut bits));
        let (Some(samples), Some(silence)) = sizes else {
            return Err(Error::Invalid {
                at,
                what: "a Musepack file's length",
            });
        };
        let rate = bits.read(3);
        let max_band = bits.read(5) as usize + 1;
        let channels = bits.read(4) as u8 + 1;
        let mid_side = bits.read(1) == 1;
        let packet_frames = 1 << (2 * bits.read(3));
        Self {
            version: 8,
            sample_rate: sample_rate(rate, at)?,
            channels,
            samples: (samples != 0).then(|| samples.saturating_sub(silence)),
            gain: Gain::default(),
            silence,
            max_band,
            mid_side,
            packet_frames,
            frames: 0,
            gapless: true,
        }
        .checked(at)
    }

    /// This header, if frames as it describes them can be read.
    fn checked(self, at: u64) -> Result<Self, Error> {
        if !(1..BANDS).contains(&self.max_band) {
            return Err(Error::Invalid {
                at,
                what: "a Musepack file's highest band",
            });
        }
        if self.channels > 2 {
            return Err(Error::Unsupported {
                at,
                what: "Musepack with more than two channels",
            });
        }
        Ok(self)
    }
}

impl Gain {
    /// Reads version 8's replay gain packet, or nothing from one of another version.
    pub(crate) fn sv8(data: &[u8]) -> Self {
        let mut bits = Bits::new(data);
        if bits.read(8) != 1 || data.len() < 9 {
            return Self::default();
        }
        // Both in 256ths of a decibel: the sound's loudness, and its peak over a 16-bit step.
        let mut next = || {
            let field = bits.read(16);
            (field != 0).then_some(field as f32 / 256.0)
        };
        let gain = |loudness: Option<f32>| loudness.map(|l| REFERENCE - l);
        let peak = |level: Option<f32>| level.map(|l| 10f32.powf(l / 20.0) / 32768.0);
        Self {
            track: gain(next()),
            track_peak: peak(next()),
            album: gain(next()),
            album_peak: peak(next()),
        }
    }
}

fn sample_rate(code: u32, at: u64) -> Result<u32, Error> {
    let rates = [44_100, 48_000, 37_800, 32_000];
    rates.get(code as usize).copied().ok_or(Error::Invalid {
        at,
        what: "a Musepack file's sample rate",
    })
}

/// A number in as many bytes as it needs, seven bits in each; `None` past 63 bits.
pub(crate) fn varint(bits: &mut Bits<'_>) -> Option<u64> {
    let mut value = 0;
    for _ in 0..9 {
        let byte = bits.read(8);
        value = value << 7 | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests;
