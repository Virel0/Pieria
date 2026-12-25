//! Decoding whole core frames (ETSI TS 102 114, clause 5): the headers, each subframe's side
//! information and subband samples, joint intensity and sum and difference coding, then the
//! synthesis filter bank and the LFE channel's interpolation.

use pieria_core::Error;
pub use pieria_core::audio::FloatBlock;
use pieria_headers::dts::{DtsCore, describe};

use crate::bits::Bits;
use crate::extension::{self, ChannelSet};
use crate::filter::{self, Modulation, Synthesis};
use crate::filter64;
use crate::header::{BANDS, CHANNELS, Header};
use crate::layout::Layout;
use crate::lbr::LbrDecoder;
use crate::lfe::Interpolator;
use crate::subframe::{self, History, LFE_SAMPLES, SLOTS, Subbands};

/// An asset's coding mode for LBR alone (table 7-5's `nuCodingMode`).
const LBR_ALONE: u8 = 2;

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
    /// 32 samples per channel for each of the frame's blocks, 512 in most streams, or 64 at
    /// twice the core's rate where X96 extends it. Planar: the core's channels in the order of
    /// [`Layout::locations`], then those XCH or XXCH add, as `speakers` names them.
    pub audio: FloatBlock<'a>,
    /// The core's channel arrangement and LFE flag.
    pub layout: Layout,
    /// Which of the core's channels there are, as a `pieria_headers::ac3::location` mask.
    pub locations: u16,
    /// What the core frame's header says, its extensions included.
    pub core: DtsCore,
    /// The dialogue normalisation gain, 0 to 31 dB below full scale (table 5-20); 0 where the
    /// encoder's revision carries none. The decoder doesn't apply it.
    pub dialnorm: u8,
    /// Whether a DTS-HD extension substream came with the core.
    pub substream: bool,
    /// The speaker each channel feeds, in order, as table 6-22 bits (`pieria_headers::dts_uhd`'s
    /// `channel` bits).
    pub speakers: &'a [u32],
    /// Whether the frame's audio is all here: false where it carries an extension this decoder
    /// steps over (LBR, lossless audio, a core in the substream, or a form of XCH, XXCH, X96 or
    /// XBR it doesn't decode), which ffmpeg's decoder decodes to other audio, or extensions whose
    /// channels would feed the same speaker; and false where XXCH gives a layout ffmpeg's decoder
    /// doesn't decode, as more than one channel set, whose channels are decoded as the
    /// specification reads but can't be checked against it.
    pub complete: bool,
    /// Whether the frame's XCH, XXCH, X96 or XBR data were damaged: the core comes out as it was
    /// coded, the stream's other channels silent and its rate kept, as ffmpeg's decoder gives
    /// such a frame's channels.
    pub damaged: bool,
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
    /// How many slots of `subbands` the last frame may have written: those after are zero.
    written: usize,
    /// The last subband samples of the frame before, for ADPCM prediction.
    history: Box<History>,
    /// The frame's decimated LFE samples.
    decimated: Vec<f32>,
    /// The decoded frame, planar.
    samples: Vec<f32>,
    /// The channels the filter banks' history belongs to.
    layout: Option<Layout>,
    /// The channel sets XCH or XXCH add to this frame, and each one's state between frames.
    sets: Vec<ChannelSet>,
    extra: Vec<Extra>,
    /// The speakers the extension sets fed in the frame before, for when they change.
    extended: Vec<u32>,
    /// The speakers an XXCH header says the core's channels feed.
    core_speakers: Option<u32>,
    /// The speaker each output channel feeds.
    speakers: Vec<u32>,
    /// What X96 decoding keeps between frames.
    wide: Wide,
    /// XBR's residual subband samples of a channel set, before they are added.
    residual: Option<Box<Subbands>>,
    /// Each of the frame's subframes' transient modes, which XBR takes.
    transients: Box<[subframe::Transients; 16]>,
    /// The channel sets and core speakers of the last frame whose XCH or XXCH data decoded,
    /// which stand in, silent, for damaged ones.
    last_sets: Vec<ChannelSet>,
    last_core: Option<u32>,
    /// DTS Express frames' decoder.
    lbr: Box<LbrDecoder>,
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
            written: 0,
            history: Box::new([[[0.0; 4]; BANDS]; CHANNELS]),
            decimated: Vec::with_capacity(LFE_SAMPLES),
            samples: Vec::new(),
            layout: None,
            sets: Vec::new(),
            extra: Vec::new(),
            extended: Vec::new(),
            core_speakers: None,
            speakers: Vec::new(),
            wide: Wide::default(),
            residual: None,
            transients: Box::new([[[0; BANDS]; CHANNELS]; 16]),
            last_sets: Vec::new(),
            last_core: None,
            lbr: Box::new(LbrDecoder::new()),
        }
    }

    /// Forgets the history of the frames before, as after a seek.
    pub fn reset(&mut self) {
        self.layout = None;
        self.lbr.reset();
    }

    /// Decodes the core frame `data` starts with, with its extensions, and says how many bytes
    /// it took with the DTS-HD extension substream after it, if any. A frame that breaks the
    /// format's rules, in its core or an extension, is an error the caller can skip; running out
    /// of data is [`Error::Truncated`]. What this decoder can't decode of the core is
    /// [`Error::Unsupported`]: channel arrangements past 3/2, encoder revisions past 7, a
    /// termination frame's partial subsubframe, and a frame with no core but LBR (DTS Express),
    /// which comes out as its stereo downmix, complete where it is taken as within an
    /// audibility bound of ffmpeg's decoder (`docs/decisions/dts-lbr.md`); what it can't decode
    /// of an extension is stepped over and the frame marked incomplete ([`Frame::complete`]).
    pub fn decode(&mut self, data: &[u8]) -> Result<(Frame<'_>, usize), Error> {
        let whole = describe(data)?;
        let Some(core) = whole.core else {
            let lbr = whole.substream.as_ref().and_then(|s| s.assets.first());
            if lbr.is_some_and(|a| a.coding_mode == LBR_ALONE) {
                return self.express(data);
            }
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
        let parts = Parts::of(data, &whole, &core, r.position());
        let sets = self.channel_sets(&parts, &h, &ranges)?;
        let wide = self.x96_sets(&parts, &h, &ranges)?;
        let xbr = self.xbr(&parts, &h, &ranges)?;
        let collided = self.place_channels(layout);
        let checked =
            extension::checked_layout(layout.amode, layout.lfe, self.core_speakers, &self.sets);
        let skipped = sets.skipped || wide.skipped || xbr.skipped || collided || !checked;
        if self.layout != Some(layout) {
            self.synthesis = Default::default();
            self.lfe = Interpolator::default();
            self.layout = Some(layout);
        }
        self.sum_difference(&h);
        let (per_slot, rate) = if self.wide.active {
            let lfe = self.lfe_alone(&h);
            self.synthesize_wide(&h, layout, &lfe);
            (filter64::BANDS, core.sample_rate * 2)
        } else {
            self.synthesize(&h, layout);
            self.synthesize_sets(&h, layout.channels(), h.blocks * filter::BANDS);
            (filter::BANDS, core.sample_rate)
        };
        let len = h.blocks * per_slot;
        self.undo_downmixes(len);
        self.range_control(&ranges, len, per_slot);
        Ok((
            Frame {
                audio: FloatBlock {
                    sample_rate: rate,
                    channels: self.speakers.len() as u8,
                    len,
                    samples: &self.samples,
                },
                layout,
                locations: layout.mask(),
                core,
                dialnorm: h.dialnorm,
                substream: whole.substream.is_some(),
                speakers: &self.speakers,
                complete: !skipped && !parts.steps_over(),
                damaged: sets.damaged || wide.damaged || xbr.damaged,
            },
            whole.size(),
        ))
    }

    /// Names each output channel's speaker, the core's in location order then the extension
    /// sets' in theirs, and forgets the extension channels' filter banks if they changed. Where
    /// two channels would feed the same speaker, as where an XXCH header names a speaker for
    /// the core that a set also feeds, the extension sets are left out, the core takes its
    /// `AMODE`'s speakers, and this says so: the frame isn't whole.
    fn place_channels(&mut self, layout: Layout) -> bool {
        self.name_channels(layout);
        let mut seen = 0u32;
        let collided = self.speakers.iter().any(|&s| {
            let again = seen & s != 0;
            seen |= s;
            again
        });
        if collided {
            self.sets.clear();
            self.core_speakers = None;
            self.name_channels(layout);
        }
        let start = layout.channels();
        let added = self.speakers.get(start..).unwrap_or_default();
        if self.layout != Some(layout) || self.extended != added {
            for extra in &mut self.extra {
                extra.synthesis = Default::default();
            }
            self.wide.synthesis.clear();
            self.extended = added.to_vec();
        }
        collided
    }

    /// Names each output channel's speaker: the core's in location order, then the extension
    /// sets' in theirs.
    fn name_channels(&mut self, layout: Layout) {
        let coded = extension::core_speakers(layout.amode, layout.lfe, self.core_speakers);
        self.speakers.clear();
        self.speakers.resize(coded.len(), 0);
        for (speaker, slot) in coded.iter().zip(layout.slots()) {
            if let Some(s) = self.speakers.get_mut(slot) {
                *s = *speaker;
            }
        }
        let added = self
            .sets
            .iter()
            .flat_map(|s| s.speakers.iter().take(s.header.channels).copied());
        self.speakers.extend(added);
    }

    /// Decodes every subframe's subband samples, and gives each one's first slot, slots and
    /// dynamic range index.
    fn subframes(&mut self, r: &mut Bits<'_>, h: &Header) -> Result<Ranges, Error> {
        // A frame may hold an eighth of the slots there are, so only those written are cleared.
        for channel in self.subbands.iter_mut() {
            channel
                .iter_mut()
                .take(self.written)
                .for_each(|slot| slot.fill(0.0));
        }
        self.written = h.blocks;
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
                None,
            )?;
            if let (Some(slot), Some(tmode)) = (
                ranges.0.get_mut(ranges.1),
                self.transients.get_mut(ranges.1),
            ) {
                *slot = (at, d.slots, d.range);
                *tmode = d.tmode;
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

mod express;
pub(crate) mod extended;
mod output;
mod rate;
mod wide;

use extended::{Extra, Parts};
use wide::Wide;

#[cfg(test)]
mod tests;
