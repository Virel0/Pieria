//! An Opus track as a container gives it (RFC 7845): one or more streams in each packet, their
//! channels mapped to the output's by the header's channel mapping (5.1.1), the pre-skip dropped
//! from the start and the output gain applied (5.1).

use pieria_core::Error;
use pieria_headers::opus::OpusConfig;

use crate::decoder::{Decoder, FloatBlock, SAMPLE_RATE};
use crate::packet::{MAX_PACKET_SAMPLES, Packet};

/// Decodes an Opus track: each packet's streams (RFC 6716, appendix B), mapped to the output
/// channels the header names, with the header's pre-skip dropped and its output gain applied.
///
/// Channels come out in the order the mapping gives them: for mapping family 0, mono or left
/// then right; for family 1, Vorbis's order (RFC 7845, 5.1.1.2), as `pieria_headers` describes;
/// for family 255, the stream's own unnamed order. A channel the mapping silences (255) is
/// zero.
#[derive(Debug, Clone)]
pub struct StreamDecoder {
    streams: Vec<Decoder>,
    out: Output,
}

/// How the streams' channels become the output's, and the output being made.
#[derive(Debug, Clone)]
struct Output {
    /// How many of the streams are stereo: the first ones.
    coupled: usize,
    /// For each output channel, the decoded channel it takes, or 255.
    map: Vec<u8>,
    /// Samples per channel still to drop from the start.
    skip: usize,
    pre_skip: usize,
    /// The output gain as a factor.
    gain: f32,
    samples: Vec<f32>,
}

impl StreamDecoder {
    /// A decoder for the track `config` describes. Mapping family 2 (ambisonics) and families
    /// past 1 other than 255 are unsupported.
    pub fn new(config: &OpusConfig) -> Result<Self, Error> {
        let (streams, coupled, map) = match (config.mapping_family, &config.mapping) {
            (0, _) => (
                1,
                usize::from(config.channels == 2),
                (0..config.channels).collect(),
            ),
            (1 | 255, Some(m)) => (
                usize::from(m.streams),
                usize::from(m.coupled),
                m.map.clone(),
            ),
            _ => {
                return Err(Error::Unsupported {
                    at: 0,
                    what: "an Opus channel mapping family other than 0, 1 and 255",
                });
            }
        };
        let streams = (0..streams)
            .map(|s| Decoder::new(if s < coupled { 2 } else { 1 }))
            .collect::<Result<_, _>>()?;
        // Q7.8 decibels (RFC 7845, 5.1).
        let gain = 10f32.powf(f32::from(config.output_gain) / (20.0 * 256.0));
        Ok(Self {
            streams,
            out: Output {
                coupled,
                map,
                skip: usize::from(config.pre_skip),
                pre_skip: usize::from(config.pre_skip),
                gain,
                samples: Vec::new(),
            },
        })
    }

    /// Forgets everything kept between packets, as after a seek, and drops the pre-skip again:
    /// RFC 7845 (4.6) asks a decoder that starts again to discard as much.
    pub fn reset(&mut self) {
        self.streams.iter_mut().for_each(Decoder::reset);
        self.out.skip = self.out.pre_skip;
    }

    /// The output channel count.
    pub fn channels(&self) -> usize {
        self.out.map.len()
    }

    /// Decodes a packet of every stream. The block holds what is left after the pre-skip,
    /// which may be nothing for the first packets. A packet whose streams break the framing
    /// rules or differ in length is an error the caller can skip, and no stream decodes it; a
    /// stream that fails to decode its part is an error too, after every stream has decoded
    /// its own.
    pub fn decode(&mut self, data: &[u8]) -> Result<FloatBlock<'_>, Error> {
        let (starts, len) = split(data, self.streams.len())?;
        self.out.start(len);
        let mut result = Ok(());
        for (s, (stream, &at)) in self.streams.iter_mut().zip(&starts).enumerate() {
            let rest = data.get(at..).unwrap_or_default();
            let decoded = Packet::parse(rest, s + 1 < starts.len())
                .and_then(|packet| stream.decode_packet(rest, &packet));
            match decoded {
                Ok(block) => self.out.place(s, &block),
                Err(e) => {
                    if result.is_ok() {
                        result = Err(e);
                    }
                }
            }
        }
        result?;
        Ok(self.out.finish(len))
    }

    /// Conceals a lost packet of `samples` samples per channel in every stream (at most
    /// 120 ms, rounded up to 2.5 ms).
    pub fn conceal(&mut self, samples: usize) -> FloatBlock<'_> {
        let len = samples
            .div_ceil(120)
            .saturating_mul(120)
            .min(MAX_PACKET_SAMPLES);
        self.out.start(len);
        for (s, stream) in self.streams.iter_mut().enumerate() {
            let block = stream.conceal(len);
            self.out.place(s, &block);
        }
        self.out.finish(len)
    }
}

/// Where each stream's part of `data` starts, all but the last self-delimited (RFC 6716,
/// appendix B), and the samples per channel they all hold. A part that breaks the framing
/// rules, or a length that differs from the first's, is an error.
fn split(data: &[u8], streams: usize) -> Result<(Vec<usize>, usize), Error> {
    let mut starts = Vec::with_capacity(streams);
    let mut at = 0;
    let mut len = None;
    for s in 0..streams {
        let rest = data.get(at..).unwrap_or_default();
        let packet = Packet::parse(rest, s + 1 < streams)?;
        starts.push(at);
        at += packet.len;
        if *len.get_or_insert(packet.samples()) != packet.samples() {
            return Err(Error::Invalid {
                at: at as u64,
                what: "Opus streams of different lengths in one packet",
            });
        }
    }
    Ok((starts, len.unwrap_or(0)))
}

impl Output {
    /// Clears the output for a packet of `len` samples per channel.
    fn start(&mut self, len: usize) {
        self.samples.clear();
        self.samples.resize(self.map.len() * len, 0.0);
    }

    /// Copies stream `s`'s block to the output channels that take its channels.
    fn place(&mut self, s: usize, block: &FloatBlock<'_>) {
        place(&mut self.samples, &self.map, self.coupled, s, block);
    }

    /// Applies the gain and drops what is left of the pre-skip from `len` samples per channel.
    fn finish(&mut self, len: usize) -> FloatBlock<'_> {
        if self.gain != 1.0 {
            self.samples.iter_mut().for_each(|s| *s *= self.gain);
        }
        let drop = self.skip.min(len);
        self.skip -= drop;
        let kept = len - drop;
        if drop > 0 {
            for c in 0..self.map.len() {
                self.samples
                    .copy_within(c * len + drop..(c + 1) * len, c * kept);
            }
        }
        let channels = self.map.len();
        FloatBlock {
            sample_rate: SAMPLE_RATE,
            channels: u8::try_from(channels).unwrap_or(u8::MAX),
            len: kept,
            samples: self.samples.get(..channels * kept).unwrap_or_default(),
        }
    }
}

/// Copies stream `s`'s channels to the output channels that map to them: decoded channel `j`
/// is the left or right of stereo stream `j / 2` below twice the coupled count, or mono stream
/// `j - coupled` after (RFC 7845, 5.1.1).
fn place(out: &mut [f32], map: &[u8], coupled: usize, s: usize, block: &FloatBlock<'_>) {
    let len = block.len;
    for (c, &j) in map.iter().enumerate() {
        let j = usize::from(j);
        let source = if j == 255 {
            None
        } else if j < 2 * coupled {
            (j / 2 == s).then_some(j % 2)
        } else {
            (j - coupled == s).then_some(0)
        };
        if let (Some(from), Some(dst)) = (source, out.get_mut(c * len..(c + 1) * len))
            && let Some(src) = block.channel(from)
        {
            dst.copy_from_slice(src);
        }
    }
}

mod threaded;

#[cfg(test)]
mod tests;
