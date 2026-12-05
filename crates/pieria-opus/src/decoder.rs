//! Decoding Opus packets (RFC 6716, 4): each frame through the layer its mode names, at
//! 48 kHz, into one planar block per packet.

use pieria_core::Error;
pub use pieria_core::audio::FloatBlock;

use crate::celt::CeltDecoder;
use crate::silk::SilkDecoder;

mod frame;

use crate::packet::{Bandwidth, MAX_PACKET_SAMPLES, Mode, Packet, Toc};

/// Opus's only output rate.
pub const SAMPLE_RATE: u32 = 48_000;

/// Decodes one Opus stream (a mono or stereo elementary stream, as RFC 6716 defines it) into
/// planar `f32` samples at 48 kHz, full scale at 1.
///
/// The output has the channel count asked for, whatever each packet codes: a stereo packet
/// decoded to mono is mixed down, a mono packet decoded to stereo is given to both channels.
#[derive(Debug, Clone)]
pub struct Decoder {
    channels: usize,
    celt: CeltDecoder,
    /// The mode of the last frame decoded, if any was.
    prev_mode: Option<Mode>,
    /// Samples per frame of the last packet, for concealing the next if it is lost.
    frame_samples: usize,
    final_range: u32,
    samples: Vec<f32>,
    silk: SilkDecoder,
    /// Whether the last frame ended with a redundant CELT frame for a switch to CELT.
    prev_redundancy: bool,
    /// The last packet's table of contents, which a lost packet's concealment follows.
    toc: Option<Toc>,
    scratch: frame::Scratch,
}

impl Decoder {
    /// A decoder giving `channels` output channels: 1 or 2.
    pub fn new(channels: u8) -> Result<Self, Error> {
        if !(1..=2).contains(&channels) {
            return Err(Error::Unsupported {
                at: 0,
                what: "an Opus decoder of other than one or two channels",
            });
        }
        let channels = usize::from(channels);
        Ok(Self {
            channels,
            celt: CeltDecoder::new(channels),
            prev_mode: None,
            frame_samples: 960,
            final_range: 0,
            samples: Vec::new(),
            silk: SilkDecoder::default(),
            prev_redundancy: false,
            toc: None,
            scratch: frame::Scratch::default(),
        })
    }

    /// Forgets everything kept between packets, as after a seek.
    pub fn reset(&mut self) {
        self.celt.reset();
        self.silk = SilkDecoder::default();
        self.prev_redundancy = false;
        self.toc = None;
        self.prev_mode = None;
        self.frame_samples = 960;
        self.final_range = 0;
    }

    /// The range coder's final state after the last frame decoded: encoders can report it, so
    /// a test can check a stream decoded as it was coded (RFC 6716, 6.1).
    pub fn final_range(&self) -> u32 {
        self.final_range
    }

    /// Decodes a packet into 120 to 5760 samples per channel. A packet that breaks the framing
    /// rules of RFC 6716, 3.4 is an error the caller can skip.
    pub fn decode(&mut self, data: &[u8]) -> Result<FloatBlock<'_>, Error> {
        let packet = Packet::parse(data, false)?;
        self.decode_packet(data, &packet)
    }

    /// Decodes `packet`, already split from `data`: for multistream packets, whose streams
    /// but the last are self-delimited.
    pub(crate) fn decode_packet(
        &mut self,
        data: &[u8],
        packet: &Packet,
    ) -> Result<FloatBlock<'_>, Error> {
        let len = packet.samples();
        let mut samples = std::mem::take(&mut self.samples);
        samples.clear();
        samples.resize(self.channels * len, 0.0);
        let frame = packet.toc.frame_samples();
        let mut result = Ok(());
        for i in 0..packet.count {
            let out = samples.get_mut(i * frame..).unwrap_or_default();
            let frame = Some(packet.frame(data, i));
            result = self.decode_frame(frame, packet.toc, out, len, packet.toc.frame_samples());
            if result.is_err() {
                break;
            }
        }
        self.frame_samples = frame;
        self.samples = samples;
        result.map(|()| self.block(len))
    }

    /// Conceals a lost packet of `samples` samples per channel, from what the packets before
    /// held: rounded up to a multiple of 2.5 ms (120 samples), and at most 120 ms.
    pub fn conceal(&mut self, samples: usize) -> FloatBlock<'_> {
        let len = samples
            .div_ceil(120)
            .saturating_mul(120)
            .min(MAX_PACKET_SAMPLES);
        let mut out = std::mem::take(&mut self.samples);
        out.clear();
        out.resize(self.channels * len, 0.0);
        if let Some(toc) = self.toc {
            // A frame at a time, as long as the last packet's, CELT's at most 20 ms and
            // SILK's at least 10 ms.
            let step = self.frame_samples.clamp(120, 960);
            let mut at = 0;
            while at < len {
                let mut n = step;
                while n > len - at && n > 120 {
                    n >>= 1;
                }
                let buf = out.get_mut(at..).unwrap_or_default();
                let n = n.min(len - at);
                if self.decode_frame(None, toc, buf, len, n).is_err() {
                    break;
                }
                at += n;
            }
        }
        self.final_range = 0;
        self.samples = out;
        self.block(len)
    }

    fn block(&self, len: usize) -> FloatBlock<'_> {
        FloatBlock {
            sample_rate: SAMPLE_RATE,
            channels: self.channels as u8,
            len,
            samples: self.samples.get(..self.channels * len).unwrap_or_default(),
        }
    }
}

/// The last CELT band a bandwidth codes, plus one.
fn end_band(bandwidth: Bandwidth) -> usize {
    match bandwidth {
        Bandwidth::Narrow => 13,
        Bandwidth::Medium | Bandwidth::Wide => 17,
        Bandwidth::SuperWide => 19,
        Bandwidth::Full => 21,
    }
}

#[cfg(test)]
mod tests;
