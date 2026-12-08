//! The decoder: a stream's setup, each frame's elements, and the channels they make.

use pieria_core::Error;
use pieria_core::audio::FloatBlock;
use pieria_headers::aac::parse_adts;

use crate::bits::Bits;
use crate::ics::{Channel, Info, Rate};
use crate::program::{Element, Program};
use crate::sbr::{self, EXTENSIONS, MAX_FILL, OUTPUT};
use crate::spectrum::Noise;
use crate::stereo::{MidSide, joint};
use crate::synth::Synth;

/// Samples a frame gives per channel.
pub const FRAME: usize = 1024;

/// What each configuration's frames hold, in order: single channels, channel pairs and
/// low-frequency channels (`docs/observations/aac-decoding.md`, "Channel configurations"), for
/// the configurations decoded: 1 to 7, 11 (6.1) and 12 (7.1, laid out as 7).
fn layout_of(configuration: u8) -> Option<&'static [Element]> {
    use Element::{Low, Pair, Single};
    Some(match configuration {
        1 => &[Single],
        2 => &[Pair],
        3 => &[Single, Pair],
        4 => &[Single, Pair, Single],
        5 => &[Single, Pair, Pair],
        6 => &[Single, Pair, Pair, Low],
        7 | 12 => &[Single, Pair, Pair, Pair, Low],
        11 => &[Single, Pair, Pair, Single, Low],
        _ => return None,
    })
}

/// One element of the layout in force: its kind, its tag where a program configuration names
/// it (a channel configuration takes its elements in order, whatever their tags), and where its
/// channels and M/S flags sit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    element: Element,
    tag: Option<u8>,
    channel: usize,
    pair: usize,
}

/// Decodes one AAC LC stream's frames to planar `f32` samples, full scale at 1, in the order
/// the frame codes its channels.
#[derive(Debug)]
pub struct Decoder {
    rate: Rate,
    sample_rate: u32,
    configuration: u8,
    /// The elements frames hold now: the configuration's, or the program configuration's.
    layout: Vec<Slot>,
    /// The program configuration in force, from the setup or a frame; None with a channel
    /// configuration.
    program: Option<Program>,
    channels: Vec<Channel>,
    /// Each pair's M/S bands, by pair in the frame.
    mid_side: Vec<MidSide>,
    synth: Vec<Synth>,
    /// The overlap of elements the layout in force doesn't have, by kind, place among that
    /// kind, and channel, for a later layout that has them again.
    kept: Vec<((Element, usize, usize), Synth)>,
    noise: Noise,
    out: Vec<f32>,
    /// The SBR data of the frame's fill elements, in order, at most one per single channel or
    /// pair.
    sbr: Vec<Fill>,
    /// How many of `sbr` the frame filled.
    sbr_count: usize,
    /// What becomes of SBR data in the frames.
    signal: Signal,
    /// SBR's decoder, once the stream is known to carry SBR.
    with_sbr: Option<sbr::Element>,
    /// Whether a mono core's SBR output is given as two channels, as ffmpeg gives it.
    stereo: bool,
    /// SBR's output, at twice the core's rate.
    sbr_out: Vec<f32>,
    /// The layout the frame being decoded replaced, put back if the frame doesn't decode.
    before: Option<Box<layout::Before>>,
}

/// What a decoder does with the SBR data of a frame's fill elements
/// (`docs/decisions/aac-he-signalling.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signal {
    /// Refuses the frame: [`Decoder::new`]'s plain AAC LC.
    Refuse,
    /// Steps over it: the setup says there's none, or the first frame had none.
    Ignore,
    /// Not known yet: the first frame read decides, as ffmpeg decides.
    FirstFrame,
    /// Decodes it.
    Decode,
    /// Refuses every frame from now on, for what it found that isn't decoded.
    Unsupported(&'static str),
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
    /// The channel configuration decoded: 0 when a program configuration gives the channels.
    pub fn configuration(&self) -> u8 {
        self.configuration
    }

    /// The program configuration whose channels the last frame gave, if a program
    /// configuration gives them (`docs/decisions/aac-program-config.md`).
    pub fn program(&self) -> Option<&Program> {
        self.program.as_ref()
    }

    /// The core's samples per second.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The decoded audio's samples per second: twice the core's with SBR. None while the
    /// first frame hasn't said, and for a stream refused before any frame decoded. Once
    /// known it never changes, so every block a decoder gives has this rate, and as many
    /// channels as the first unless a program configuration in a frame changes them.
    pub fn output_rate(&self) -> Option<u32> {
        match self.signal {
            Signal::Refuse | Signal::Ignore => Some(self.sample_rate),
            // A whole stream is refused before any block, but for SBR with a program
            // configuration that a later frame brings, after SBR's blocks.
            Signal::Unsupported(_) if self.with_sbr.is_some() => Some(2 * self.sample_rate),
            Signal::FirstFrame | Signal::Unsupported(_) => None,
            Signal::Decode => Some(2 * self.sample_rate),
        }
    }

    /// What every frame is refused for from now on, once the stream turned out to need what
    /// isn't decoded (SBR with more than two channels, or with a program configuration): a
    /// refusal of the whole stream, unlike a frame that doesn't decode.
    pub fn refusal(&self) -> Option<&'static str> {
        match self.signal {
            Signal::Unsupported(what) => Some(what),
            _ => None,
        }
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
        // A header with a channel configuration lays the frame out again, after a program
        // configuration in an earlier frame, as ffmpeg takes it.
        if self.configuration != 0 && self.program.is_some() {
            self.keep_layout();
            self.use_configuration();
        }
        Ok((self.decode(payload)?, used))
    }

    /// The SBR decoder, if the stream has SBR.
    #[cfg(test)]
    pub(crate) fn sbr_element(&self) -> Option<&sbr::Element> {
        self.with_sbr.as_ref()
    }

    /// The SBR data of the last frame read, in order.
    #[cfg(test)]
    pub(crate) fn sbr_data(&self) -> &[Fill] {
        self.sbr.get(..self.sbr_count).unwrap_or_default()
    }

    /// Decodes one frame: an ADTS frame's payload, an MP4 sample or a Matroska block. A frame
    /// that doesn't decode leaves the decoder as it was, the layout included: a program
    /// configuration in it lays out the frames after it only once it decodes. The exception
    /// is a frame refused as unsupported for what the stream turned out to need (SBR with more
    /// than two channels, or with a program configuration): every frame after it is refused
    /// the same way, and a caller that already took blocks from the stream should end it with
    /// that error.
    pub fn decode(&mut self, frame: &[u8]) -> Result<FloatBlock<'_>, Error> {
        let decoded = self.decode_frame(frame);
        let before = self.before.take();
        if let (Err(_), Some(before)) = (&decoded, before) {
            self.restore(*before);
        }
        decoded.map(|()| self.block())
    }

    /// [`Decoder::decode`]'s work, leaving the layout a frame's program replaced in `before`.
    fn decode_frame(&mut self, frame: &[u8]) -> Result<(), Error> {
        let mut bits = Bits::new(frame);
        let read = self.read_frame(&mut bits);
        match self.signal {
            Signal::Unsupported(what) => return Err(Error::Unsupported { at: 0, what }),
            // A frame carrying SBR is HE-AAC, refused whatever else it holds.
            Signal::Refuse if self.sbr_count > 0 => {
                return Err(Error::Unsupported {
                    at: 0,
                    what: "HE-AAC's SBR",
                });
            }
            _ => {}
        }
        read?;
        // A program that came with a whole frame is the stream's, not damage: with SBR, which
        // isn't decoded with one, the stream is refused.
        if self.with_sbr.is_some() && self.before.is_some() {
            return Err(self.refuse("SBR with a program configuration"));
        }
        if self.signal == Signal::FirstFrame {
            self.decide()?;
        }
        let rate = self.rate;
        for slot in &self.layout {
            let n = slot.element.channels();
            let chans = self
                .channels
                .get_mut(slot.channel..slot.channel + n)
                .unwrap_or_default();
            for ch in chans.iter_mut() {
                ch.dequantize(&rate, &mut self.noise);
            }
            if let ([left, right], Some(ms)) = (chans, self.mid_side.get(slot.pair)) {
                joint(left, right, ms, &rate);
            }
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
        }
        Ok(())
    }

    /// The block the last frame decoded gave (silence before the first).
    pub fn block(&self) -> FloatBlock<'_> {
        if self.with_sbr.is_some() {
            return FloatBlock {
                sample_rate: 2 * self.sample_rate,
                channels: (self.channels.len() + usize::from(self.stereo)) as u8,
                len: OUTPUT,
                samples: &self.sbr_out,
            };
        }
        FloatBlock {
            sample_rate: self.sample_rate,
            channels: self.channels.len() as u8,
            len: FRAME,
            samples: &self.out,
        }
    }

    /// Reads a frame's elements into the channels, checking they are the layout's, and keeps
    /// the SBR data of its fill elements. A program configuration before the channels lays the
    /// frame out, and, once the frame decodes, the frames after it.
    pub(crate) fn read_frame(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let rate = self.rate;
        let (mut next, mut filled, mut last) = (0usize, 0u64, None);
        let mut program_read = false;
        self.sbr_count = 0;
        loop {
            let id = bits.read(3)?;
            if id == 7 {
                break;
            }
            let element = match id {
                0 => Element::Single,
                1 => Element::Pair,
                3 => Element::Low,
                4 => {
                    bits.skip(4)?;
                    skip_data(bits)?;
                    continue;
                }
                5 => {
                    if program_read {
                        Program::skip(bits)?;
                        self.later_program(bits)?;
                        continue;
                    }
                    // ffmpeg takes a frame's first program configuration, before its channels.
                    let program = Program::read(bits).map_err(|e| self.refusal_of(e))?;
                    if last.is_some() {
                        return Err(bits.invalid("a program configuration after channels"));
                    }
                    self.frame_program(program);
                    program_read = true;
                    continue;
                }
                6 => {
                    let tag = bits.read(4)?;
                    let slot = self.sbr.get_mut(self.sbr_count);
                    if fill(bits, tag, slot, last == Some(Element::Pair))? {
                        self.sbr_count += 1;
                    }
                    continue;
                }
                _ => return Err(bits.unsupported("AAC coupling channels")),
            };
            let tag = bits.read(4)? as u8;
            let index = self.slot_of(element, tag, &mut next, bits)?;
            if filled >> index & 1 == 1 {
                return Err(bits.invalid("an element twice in a frame"));
            }
            filled |= 1 << index;
            last = Some(element);
            let slot = *self.layout.get(index).ok_or(bits.invalid("an element"))?;
            if element == Element::Pair {
                let ms = self.mid_side.get_mut(slot.pair);
                let chans = self.channels.get_mut(slot.channel..slot.channel + 2);
                let (Some(ms), Some([left, right])) = (ms, chans) else {
                    return Err(bits.invalid("a pair"));
                };
                read_pair(bits, &rate, left, right, ms)?;
            } else {
                let ch = self.channels.get_mut(slot.channel);
                ch.ok_or(bits.invalid("a channel"))?
                    .read(bits, &rate, None)?;
            }
        }
        if !self.has_layout() {
            return Err(bits.invalid("a frame before any program configuration"));
        }
        if filled.count_ones() as usize != self.layout.len() {
            return Err(bits.invalid("a frame without every channel of its layout"));
        }
        Ok(())
    }

    /// The layout's index of a frame's element: the next one for a channel configuration, the
    /// one with its kind and tag for a program configuration.
    fn slot_of(
        &self,
        element: Element,
        tag: u8,
        next: &mut usize,
        bits: &Bits<'_>,
    ) -> Result<usize, Error> {
        let index = if self.program.is_some() {
            self.layout
                .iter()
                .position(|s| s.element == element && s.tag == Some(tag))
        } else {
            let i = *next;
            *next += 1;
            self.layout
                .get(i)
                .is_some_and(|s| s.element == element)
                .then_some(i)
        };
        index.ok_or(bits.invalid("an element the layout doesn't have"))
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
pub(crate) fn skip_data(bits: &mut Bits<'_>) -> Result<(), Error> {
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
    let count = fill_count(bits, tag)?;
    if !is_sbr(bits, count) {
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

/// A fill element's byte count, from its 4-bit `tag` (15 adds a byte, less one).
fn fill_count(bits: &mut Bits<'_>, tag: u32) -> Result<usize, Error> {
    let mut count = tag as usize;
    if count == 15 {
        count += bits.read(8)? as usize;
        count -= 1;
    }
    Ok(count)
}

/// Whether a fill element's `count` bytes, next, are SBR data.
fn is_sbr(bits: &Bits<'_>, count: usize) -> bool {
    count > 0 && EXTENSIONS.iter().any(|&e| bits.peek(4) == u32::from(e))
}

/// Steps over a fill element after its type, and says whether it held no SBR data.
pub(crate) fn skip_fill(bits: &mut Bits<'_>) -> Result<bool, Error> {
    let tag = bits.read(4)?;
    let count = fill_count(bits, tag)?;
    let sbr = is_sbr(bits, count);
    bits.skip(8 * count)?;
    Ok(!sbr)
}

mod layout;
mod setup;

pub use setup::{Extensions, extensions};

#[cfg(test)]
mod tests;
