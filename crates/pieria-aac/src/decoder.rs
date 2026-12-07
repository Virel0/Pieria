//! The decoder: a stream's setup, each frame's elements, and the channels they make.

use pieria_core::Error;
use pieria_core::audio::FloatBlock;
use pieria_headers::aac::{AacConfig, AdtsHeader, SAMPLE_RATES, parse_adts};

use crate::bits::Bits;
use crate::ics::{Channel, Info, Rate};
use crate::sbr::{self, EXTENSIONS, MAX_FILL, OUTPUT};
use crate::spectrum::Noise;
use crate::stereo::{MidSide, joint};
use crate::synth::Synth;

/// Samples a frame gives per channel.
pub const FRAME: usize = 1024;

/// What each configuration's frames hold, in order: single channels, channel pairs and
/// low-frequency channels (`docs/observations/aac-decoding.md`, "Channel configurations").
const LAYOUTS: [&[Element]; 7] = [
    &[Element::Single],
    &[Element::Pair],
    &[Element::Single, Element::Pair],
    &[Element::Single, Element::Pair, Element::Single],
    &[Element::Single, Element::Pair, Element::Pair],
    &[Element::Single, Element::Pair, Element::Pair, Element::Low],
    &[
        Element::Single,
        Element::Pair,
        Element::Pair,
        Element::Pair,
        Element::Low,
    ],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
    Single,
    Pair,
    Low,
}

/// Decodes one AAC LC stream's frames to planar `f32` samples, full scale at 1, in the order
/// the frame codes its channels.
#[derive(Debug)]
pub struct Decoder {
    rate: Rate,
    sample_rate: u32,
    configuration: u8,
    layout: &'static [Element],
    channels: Vec<Channel>,
    /// Each pair's M/S bands, by pair in the frame.
    mid_side: Vec<MidSide>,
    synth: Vec<Synth>,
    noise: Noise,
    out: Vec<f32>,
    /// The SBR data of the frame's fill elements, in order, at most one per single channel or
    /// pair.
    sbr: Vec<Fill>,
    /// How many of `sbr` the frame filled.
    sbr_count: usize,
    /// SBR's decoder, for a stream known to carry SBR.
    with_sbr: Option<sbr::Element>,
    /// Its output, at twice the core's rate.
    sbr_out: Vec<f32>,
}

/// One fill element's SBR data: its bytes from the extension type on, and whether it came
/// after a channel pair.
#[derive(Debug, Clone)]
pub(crate) struct Fill {
    pub(crate) bytes: [u8; MAX_FILL],
    pub(crate) len: usize,
    pub(crate) pair: bool,
}

impl Default for Fill {
    fn default() -> Self {
        Self {
            bytes: [0; MAX_FILL],
            len: 0,
            pair: false,
        }
    }
}

impl Decoder {
    /// A decoder for AAC LC at `sample_rate` with channel configuration `configuration`, 1 to
    /// 7. 7350 Hz, which only one of the two decoders measured takes, and the configurations
    /// whose layout wasn't observed, are refused.
    pub fn new(sample_rate: u32, configuration: u8) -> Result<Self, Error> {
        let unsupported = |what| Error::Unsupported { at: 0, what };
        let index = SAMPLE_RATES
            .iter()
            .position(|&r| r == sample_rate)
            .ok_or(unsupported("an AAC sample rate not measured"))?;
        let rate = Rate::new(index).ok_or(unsupported("AAC at 7350 Hz, not measured"))?;
        let layout = configuration
            .checked_sub(1)
            .and_then(|i| LAYOUTS.get(usize::from(i)))
            .copied()
            .ok_or(unsupported(
                "an AAC channel configuration other than 1 to 7",
            ))?;
        let count = layout
            .iter()
            .map(|e| if *e == Element::Pair { 2 } else { 1 })
            .sum();
        let pairs = layout.iter().filter(|e| **e == Element::Pair).count();
        let coded = layout.iter().filter(|e| **e != Element::Low).count();
        Ok(Self {
            rate,
            sample_rate,
            configuration,
            layout,
            channels: vec![Channel::default(); count],
            mid_side: vec![MidSide::default(); pairs],
            synth: vec![Synth::default(); count],
            noise: Noise::default(),
            out: vec![0.0; count * FRAME],
            sbr: vec![Fill::default(); coded],
            sbr_count: 0,
            with_sbr: None,
            sbr_out: Vec::new(),
        })
    }

    /// A decoder for a stream known to carry SBR (HE-AAC): `sample_rate` the core's,
    /// configuration 1 or 2, whose fill elements' place for more channels wasn't observed.
    /// Each frame gives 2048 samples a channel at twice the core's rate; one without SBR data
    /// gives the core alone at that rate (`docs/decisions/aac-sbr-decode.md`).
    pub fn new_sbr(sample_rate: u32, configuration: u8) -> Result<Self, Error> {
        if !(1..=2).contains(&configuration) {
            return Err(Error::Unsupported {
                at: 0,
                what: "SBR with more than two channels",
            });
        }
        let mut out = Self::new(sample_rate, configuration)?;
        let index = SAMPLE_RATES
            .iter()
            .position(|&r| r == sample_rate)
            .unwrap_or_default();
        out.with_sbr = Some(sbr::Element::new(index, configuration == 2));
        out.sbr_out = vec![0.0; usize::from(configuration) * OUTPUT];
        Ok(out)
    }

    /// A decoder for the stream an AudioSpecificConfig describes (MP4's `esds`, Matroska's
    /// codec private data). HE-AAC, whose SBR and parametric stereo Pieria doesn't decode yet,
    /// and object types other than AAC LC are refused.
    pub fn from_config(config: &AacConfig) -> Result<Self, Error> {
        if config.sbr == Some(true) || config.ps {
            return Err(Error::Unsupported {
                at: 0,
                what: "HE-AAC (SBR or parametric stereo)",
            });
        }
        if config.object_type != 2 {
            return Err(Error::Unsupported {
                at: 0,
                what: "an AAC object type other than LC",
            });
        }
        Self::new(config.sample_rate, config.channel_configuration)
    }

    /// A decoder for the stream an ADTS header starts.
    pub fn from_adts(header: &AdtsHeader) -> Result<Self, Error> {
        if header.object_type != 2 {
            return Err(Error::Unsupported {
                at: 2,
                what: "an AAC object type other than LC",
            });
        }
        Self::new(header.sample_rate, header.channel_configuration)
    }

    /// The channel configuration decoded.
    pub fn configuration(&self) -> u8 {
        self.configuration
    }

    /// Samples per second.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Decodes the ADTS frame `data` starts with, and says how many bytes it took.
    pub fn decode_adts(&mut self, data: &[u8]) -> Result<(FloatBlock<'_>, usize), Error> {
        let header = parse_adts(data)?;
        if header.sample_rate != self.sample_rate
            || header.channel_configuration != self.configuration
        {
            return Err(Error::Invalid {
                at: 0,
                what: "an ADTS frame whose rate or channels differ from the stream's",
            });
        }
        let payload =
            data.get(header.header_size..header.frame_length)
                .ok_or(Error::Truncated {
                    at: data.len() as u64,
                })?;
        let used = header.frame_length;
        Ok((self.decode(payload)?, used))
    }

    /// The SBR data of the last frame read, in order.
    #[cfg(test)]
    pub(crate) fn sbr_data(&self) -> &[Fill] {
        self.sbr.get(..self.sbr_count).unwrap_or_default()
    }

    /// Decodes one frame: an ADTS frame's payload, an MP4 sample or a Matroska block. A frame
    /// that doesn't decode leaves the decoder as it was.
    pub fn decode(&mut self, frame: &[u8]) -> Result<FloatBlock<'_>, Error> {
        let mut bits = Bits::new(frame);
        let read = self.read_frame(&mut bits);
        // A frame carrying SBR is HE-AAC, refused whatever else it holds.
        if self.sbr_count > 0 && self.with_sbr.is_none() {
            return Err(Error::Unsupported {
                at: 0,
                what: "HE-AAC's SBR",
            });
        }
        read?;
        let rate = self.rate;
        let mut channel = 0;
        let mut pair = 0;
        for element in self.layout {
            let n = if *element == Element::Pair { 2 } else { 1 };
            let chans = self
                .channels
                .get_mut(channel..channel + n)
                .unwrap_or_default();
            for ch in chans.iter_mut() {
                ch.dequantize(&rate, &mut self.noise);
            }
            if let [left, right] = chans {
                if let Some(ms) = self.mid_side.get(pair) {
                    joint(left, right, ms, &rate);
                }
                pair += 1;
            }
            channel += n;
        }
        for ((ch, synth), out) in self
            .channels
            .iter_mut()
            .zip(&mut self.synth)
            .zip(self.out.chunks_mut(FRAME))
        {
            ch.tns.apply(&mut ch.spectrum, &ch.info, &rate);
            synth.run(&ch.spectrum, ch.info.sequence, ch.info.shape, out);
        }
        if let Some(element) = &mut self.with_sbr {
            let fill = self
                .sbr
                .get(..self.sbr_count)
                .and_then(|f| f.first())
                .map(|f| f.bytes.get(..f.len).unwrap_or_default());
            element.frame(fill, &self.out, &mut self.sbr_out);
            return Ok(FloatBlock {
                sample_rate: 2 * self.sample_rate,
                channels: self.channels.len() as u8,
                len: OUTPUT,
                samples: &self.sbr_out,
            });
        }
        Ok(FloatBlock {
            sample_rate: self.sample_rate,
            channels: self.channels.len() as u8,
            len: FRAME,
            samples: &self.out,
        })
    }

    /// Reads a frame's elements into the channels, checking they are the configuration's, and
    /// keeps the SBR data of its fill elements.
    pub(crate) fn read_frame(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let rate = self.rate;
        let (mut next, mut channel, mut pair) = (0usize, 0, 0);
        self.sbr_count = 0;
        loop {
            let id = bits.read(3)?;
            if id == 7 {
                break;
            }
            let tag = bits.read(4)?;
            let element = match id {
                0 => Element::Single,
                1 => Element::Pair,
                3 => Element::Low,
                4 => {
                    skip_data(bits)?;
                    continue;
                }
                6 => {
                    let after_pair = next
                        .checked_sub(1)
                        .and_then(|i| self.layout.get(i))
                        .is_some_and(|e| *e == Element::Pair);
                    let slot = self.sbr.get_mut(self.sbr_count);
                    if fill(bits, tag, slot, after_pair)? {
                        self.sbr_count += 1;
                    }
                    continue;
                }
                2 => return Err(bits.unsupported("AAC coupling channels")),
                _ => return Err(bits.unsupported("an AAC program configuration in a frame")),
            };
            if self.layout.get(next) != Some(&element) {
                return Err(bits.invalid("an element the channel configuration doesn't have"));
            }
            next += 1;
            if element == Element::Pair {
                let ms = self.mid_side.get_mut(pair).ok_or(bits.invalid("a pair"))?;
                let chans = self.channels.get_mut(channel..channel + 2);
                let Some([left, right]) = chans else {
                    return Err(bits.invalid("a pair"));
                };
                read_pair(bits, &rate, left, right, ms)?;
                pair += 1;
                channel += 2;
            } else {
                let ch = self
                    .channels
                    .get_mut(channel)
                    .ok_or(bits.invalid("a channel"))?;
                ch.read(bits, &rate, None)?;
                channel += 1;
            }
        }
        if next != self.layout.len() {
            return Err(bits.invalid("a frame without every channel of its configuration"));
        }
        Ok(())
    }
}

/// Reads a channel pair: its common window information and M/S flags, if any, then both
/// channels.
fn read_pair(
    bits: &mut Bits<'_>,
    rate: &Rate,
    left: &mut Channel,
    right: &mut Channel,
    ms: &mut MidSide,
) -> Result<(), Error> {
    *ms = MidSide::default();
    let mut common = None;
    if bits.bit()? {
        let info = Info::read(bits, rate)?;
        match bits.read(2)? {
            0 => {}
            1 => {
                for flags in ms.flags.iter_mut().take(info.group_count) {
                    for f in flags.iter_mut().take(info.max_sfb) {
                        *f = bits.bit()?;
                    }
                }
            }
            2 => {
                for flags in ms.flags.iter_mut().take(info.group_count) {
                    flags.fill(true);
                }
            }
            _ => return Err(bits.invalid("M/S mask 3")),
        }
        common = Some(info);
    }
    left.read(bits, rate, common)?;
    right.read(bits, rate, common)?;
    if common.is_none() {
        *ms = MidSide::default();
    }
    Ok(())
}

/// Steps over a data stream element: an align flag, a count (255 adds a second), the bytes.
fn skip_data(bits: &mut Bits<'_>) -> Result<(), Error> {
    let align = bits.bit()?;
    let mut count = bits.read(8)? as usize;
    if count == 255 {
        count += bits.read(8)? as usize;
    }
    if align {
        bits.align()?;
    }
    bits.skip(8 * count)
}

/// Reads a fill element: SBR data (extension types 13 and 14,
/// `docs/observations/aac-setup-data.md`) goes to `slot`, and says so; anything else is
/// stepped over. SBR data beyond one per single channel or pair is refused.
fn fill(bits: &mut Bits<'_>, tag: u32, slot: Option<&mut Fill>, pair: bool) -> Result<bool, Error> {
    let mut count = tag as usize;
    if count == 15 {
        count += bits.read(8)? as usize;
        count -= 1;
    }
    if count == 0 || !EXTENSIONS.iter().any(|&e| bits.peek(4) == u32::from(e)) {
        bits.skip(8 * count)?;
        return Ok(false);
    }
    let slot = slot.ok_or(bits.invalid("more SBR data than the frame has channels for"))?;
    let out = slot
        .bytes
        .get_mut(..count)
        .ok_or(bits.invalid("a fill element"))?;
    bits.copy(out)?;
    slot.len = count;
    slot.pair = pair;
    Ok(true)
}

#[cfg(test)]
mod tests;
