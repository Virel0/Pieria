//! Decoding whole core frames (ETSI TS 102 114, clause 5): the headers, each subframe's side
//! information and subband samples, joint intensity and sum and difference coding, then the
//! synthesis filter bank and the LFE channel's interpolation.

use pieria_core::Error;
pub use pieria_core::audio::FloatBlock;
use pieria_headers::dts::{DtsCore, describe};

use crate::bits::Bits;
use crate::filter::{self, Modulation, Synthesis};
use crate::header::{BANDS, CHANNELS, Header};
use crate::layout::Layout;
use crate::lfe::Interpolator;
use crate::subframe::{self, History, LFE_SAMPLES, SLOTS, Subbands};

/// What the host asks of the decoder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// How much of the stream's dynamic range coefficients (`RANGE`, 5.5.1) to apply, where a
    /// frame carries them: 0, the default, not at all, 1 as the encoder meant, and values
    /// between scale their gains in decibels. The specification leaves applying them to the
    /// decoder.
    pub dynamic_range: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self { dynamic_range: 0.0 }
    }
}

/// A decoded frame: its audio and what it says about it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame<'a> {
    /// 32 samples per channel for each of the frame's blocks: 512 in most streams. Planar, in
    /// the order of [`Layout::locations`].
    pub audio: FloatBlock<'a>,
    /// The core's channel arrangement and LFE flag.
    pub layout: Layout,
    /// Which channels there are, as a `pieria_headers::ac3::location` mask.
    pub locations: u16,
    /// What the core frame's header says, its extensions included.
    pub core: DtsCore,
    /// The dialogue normalisation gain, 0 to 31 dB below full scale (table 5-20); 0 where the
    /// encoder's revision carries none. The decoder doesn't apply it.
    pub dialnorm: u8,
    /// Whether a DTS-HD extension substream came with the core: it is stepped over.
    pub substream: bool,
}

/// Decodes DTS core frames one at a time, keeping the filter banks' history between them.
/// Frames come from a raw stream or a container, where a Matroska block or an MP4 sample holds
/// one, with its DTS-HD extension substream if it has one; each call says how many bytes it
/// took, so a buffer of several decodes in turn.
#[derive(Debug, Clone)]
pub struct Decoder {
    options: Options,
    modulation: Modulation,
    synthesis: [Synthesis; CHANNELS],
    lfe: Interpolator,
    subbands: Box<Subbands>,
    /// The last subband samples of the frame before, for ADPCM prediction.
    history: Box<History>,
    /// The frame's decimated LFE samples.
    decimated: Vec<f32>,
    /// The decoded frame, planar.
    samples: Vec<f32>,
    /// The channels the filter banks' history belongs to.
    layout: Option<Layout>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new(Options::default())
    }
}

/// Two channels by their places in the coded order.
type Pair = Option<(usize, usize)>;

/// Where the front and the surround pairs are in the coded order of each `AMODE`.
fn pairs(amode: u8) -> (Pair, Pair) {
    match amode {
        2..=4 | 6 => (Some((0, 1)), None),
        5 | 7 => (Some((1, 2)), None),
        8 => (Some((0, 1)), Some((2, 3))),
        9 => (Some((1, 2)), Some((3, 4))),
        _ => (None, None),
    }
}

impl Decoder {
    /// A decoder with `options`.
    pub fn new(options: Options) -> Self {
        Self {
            options,
            modulation: Modulation::default(),
            synthesis: Default::default(),
            lfe: Interpolator::default(),
            subbands: Box::new([[[0.0; BANDS]; SLOTS]; CHANNELS]),
            history: Box::new([[[0.0; 4]; BANDS]; CHANNELS]),
            decimated: Vec::with_capacity(LFE_SAMPLES),
            samples: Vec::new(),
            layout: None,
        }
    }

    /// Forgets the history of the frames before, as after a seek.
    pub fn reset(&mut self) {
        self.layout = None;
    }

    /// Decodes the core frame `data` starts with, and says how many bytes it took with the
    /// DTS-HD extension substream after it, if any. A frame that breaks the format's rules is
    /// an error the caller can skip; running out of data is [`Error::Truncated`]. What this
    /// decoder can't decode is [`Error::Unsupported`]: channel arrangements past 3/2, encoder
    /// revisions past 7, a termination frame's partial subsubframe, and a frame with no core.
    pub fn decode(&mut self, data: &[u8]) -> Result<(Frame<'_>, usize), Error> {
        let whole = describe(data)?;
        let Some(core) = whole.core else {
            return Err(Error::Unsupported {
                at: 0,
                what: "a DTS-HD frame without a core",
            });
        };
        // The extension substream's header gives its size; the frame isn't whole until all of
        // it is there.
        if whole.size() > data.len() {
            return Err(Error::Truncated {
                at: data.len() as u64,
            });
        }
        let bytes = data.get(..core.size).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        let mut r = Bits::new(bytes);
        let h = Header::read(bytes, &mut r)?;
        let layout = Layout {
            amode: core.amode,
            lfe: h.lff > 0,
        };
        // Prediction carries on from the frame before only where HFLAG says, and only from
        // the same channels.
        if self.layout != Some(layout) || !h.history {
            *self.history = [[[0.0; 4]; BANDS]; CHANNELS];
        }
        let ranges = self.subframes(&mut r, &h)?;
        subframe::keep(&self.subbands, h.blocks, &mut self.history);
        if self.layout != Some(layout) {
            self.synthesis = Default::default();
            self.lfe = Interpolator::default();
            self.layout = Some(layout);
        }
        self.sum_difference(&h);
        self.synthesize(&h, layout, &ranges);
        let len = h.blocks * filter::BANDS;
        Ok((
            Frame {
                audio: FloatBlock {
                    sample_rate: core.sample_rate,
                    channels: layout.channels() as u8,
                    len,
                    samples: &self.samples,
                },
                layout,
                locations: layout.mask(),
                core,
                dialnorm: h.dialnorm,
                substream: whole.substream.is_some(),
            },
            whole.size(),
        ))
    }

    /// Decodes every subframe's subband samples, and gives each one's first slot, slots and
    /// dynamic range index.
    fn subframes(&mut self, r: &mut Bits<'_>, h: &Header) -> Result<Ranges, Error> {
        for slot in self.subbands.iter_mut().flatten() {
            slot.fill(0.0);
        }
        self.decimated.clear();
        let mut ranges = Ranges::default();
        let mut at = 0;
        for _ in 0..h.subframes {
            let d = subframe::decode(
                r,
                h,
                at,
                &mut self.subbands,
                &self.history,
                &mut self.decimated,
            )?;
            if let Some(slot) = ranges.0.get_mut(ranges.1) {
                *slot = (at, d.slots, d.range);
                ranges.1 += 1;
            }
            at += d.slots;
        }
        if at != h.blocks {
            return Err(r.invalid("DTS subframes with fewer samples than the frame"));
        }
        Ok(ranges)
    }
}

/// Each subframe's first slot, slots and dynamic range index, and how many there are.
#[derive(Debug, Default)]
struct Ranges([(usize, usize, Option<u8>); 16], usize);

mod output;

#[cfg(test)]
mod tests;
