//! Encoding Opus (RFC 6716): 48 kHz mono or stereo, as CELT-only packets of one 20 ms frame
//! each at a variable bit rate around a target (`docs/decisions/opus-encoder.md`).

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits};

use crate::SAMPLE_RATE;
use crate::celt::encoder::{CeltEncoder, FRAME, MAX_BYTES};

/// Samples the decoded stream runs behind the input: CELT's overlap, 2.5 ms. A container's
/// pre-skip (RFC 7845) drops them; measured through the decoder in the tests.
pub const DELAY: usize = 120;

/// Samples per channel in each packet: one 20 ms frame.
pub const PACKET_SAMPLES: usize = FRAME;

/// The table of contents' configuration for CELT-only fullband 20 ms frames (RFC 6716, 3.1).
const CONFIG: u8 = 31;

/// The lowest and highest target bit rates taken, in bits a second.
const BITRATES: std::ops::RangeInclusive<u32> = 6_000..=510_000;

/// What to encode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// 1 or 2.
    pub channels: u8,
    /// The target bit rate in bits a second, from 6,000 to 510,000; packets vary around it.
    pub bitrate: u32,
}

/// What a finished stream holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    /// Packets written.
    pub packets: u64,
    /// Samples per channel given.
    pub samples: u64,
}

/// Encodes audio to Opus packets, a block at a time.
#[derive(Debug, Clone)]
pub struct Encoder {
    settings: Settings,
    celt: CeltEncoder,
    /// The next frame's samples, interleaved, as far as they have come.
    pcm: Vec<f32>,
    /// Samples per channel in `pcm`.
    held: usize,
    given: u64,
    packets: u64,
}

impl Encoder {
    /// An encoder for the stream `settings` describe; its memory, about 60 KB, is checked
    /// against `limits`.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        if !(1..=2).contains(&settings.channels) {
            return Err(Error::Unsupported {
                at: 0,
                what: "an Opus encoder of other than one or two channels",
            });
        }
        if !BITRATES.contains(&settings.bitrate) {
            return Err(Error::Unsupported {
                at: 0,
                what: "an Opus bit rate outside 6 to 510 kbit/s",
            });
        }
        limits.allocation(64 * 1024, 0)?;
        let channels = usize::from(settings.channels);
        Ok(Self {
            settings,
            celt: CeltEncoder::new(channels),
            pcm: vec![0.0; channels * FRAME],
            held: 0,
            given: 0,
            packets: 0,
        })
    }

    /// The settings.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The range coder's final state after the last packet, which a decoder ends the same
    /// packet on (RFC 6716, 6.1).
    pub fn final_range(&self) -> u32 {
        self.celt.final_range()
    }

    /// Adds `block`, which must have the settings' channels at 48 kHz; calls `each` with every
    /// packet it completes and the packet's final range, which a decoder ends the packet on. Samples that aren't numbers are taken as silence.
    pub fn push(
        &mut self,
        block: &FloatBlock<'_>,
        mut each: impl FnMut(&[u8], u32) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let channels = usize::from(self.settings.channels);
        if usize::from(block.channels) != channels || block.sample_rate != SAMPLE_RATE {
            return Err(Error::Invalid {
                at: self.given,
                what: "a block whose channels or sample rate differ from the encoder's",
            });
        }
        if block.samples.len() < channels * block.len {
            return Err(Error::Invalid {
                at: self.given,
                what: "a block with fewer samples than it says",
            });
        }
        let mut done = 0;
        while done < block.len {
            let take = (FRAME - self.held).min(block.len - done);
            for c in 0..channels {
                let from = block
                    .samples
                    .get(c * block.len + done..c * block.len + done + take)
                    .unwrap_or_default();
                let to = self
                    .pcm
                    .iter_mut()
                    .skip(self.held * channels + c)
                    .step_by(channels);
                for (t, &f) in to.zip(from) {
                    *t = f;
                }
            }
            done += take;
            self.held += take;
            self.given += take as u64;
            if self.held == FRAME {
                self.packet(&mut each)?;
            }
        }
        Ok(())
    }

    /// Encodes what's left, padded with silence, in as many packets as it takes for every
    /// sample given to come out of a decoder after the [`DELAY`]; calls `each` with them and
    /// their final ranges.
    pub fn finish(
        mut self,
        mut each: impl FnMut(&[u8], u32) -> Result<(), Error>,
    ) -> Result<Summary, Error> {
        let needed = (self.given + DELAY as u64).div_ceil(FRAME as u64);
        while self.packets < needed {
            let channels = usize::from(self.settings.channels);
            self.pcm
                .get_mut(self.held * channels..)
                .unwrap_or_default()
                .fill(0.0);
            self.packet(&mut each)?;
        }
        Ok(Summary {
            packets: self.packets,
            samples: self.given,
        })
    }

    /// Codes the frame held into a packet and gives it to `each` with its final range.
    fn packet(
        &mut self,
        each: &mut impl FnMut(&[u8], u32) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let stereo = u8::from(self.settings.channels == 2);
        let bitrate = i32::try_from(self.settings.bitrate).unwrap_or(i32::MAX);
        let frame = self.celt.encode(&self.pcm, bitrate);
        let mut packet = Vec::with_capacity(1 + MAX_BYTES);
        packet.push(CONFIG << 3 | stereo << 2);
        packet.extend_from_slice(&frame);
        self.held = 0;
        self.packets += 1;
        each(&packet, self.celt.final_range())
    }
}

#[cfg(test)]
mod tests;
