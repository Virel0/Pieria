//! Decoding whole sync frames: the header and CRCs, then the audio blocks, each through bit
//! allocation, mantissas, decoupling, rematrixing, dynamic range and the inverse transform
//! (ETSI TS 102 366, clause 5 and annex E).

use pieria_core::Error;
pub use pieria_core::audio::FloatBlock;

use crate::allocation::{self, BINS};
use crate::bits::Bits;
use crate::bsi::Header;
use crate::eac3::aht::{self, HEBAP, Planes};
use crate::eac3::{Audfrm, Extra};
use crate::imdct::{BLOCK, Imdct};
use crate::layout::Layout;
use crate::mantissa::{self, Dither, Groups};
use crate::side::{self, Context};
use crate::state::{CPL, LFE, MAX_FULL, SETS, State};
use crate::tables::{BAP, FAST_GAIN};
pub(crate) use unit::Unit;

/// The most blocks in a frame.
const BLOCKS: usize = 6;
/// Samples per channel in an AC-3 frame, and in an E-AC-3 frame of six blocks.
pub const FRAME_SAMPLES: usize = BLOCKS * BLOCK;
/// The most channels: a programme of E-AC-3 substreams holds up to 16 (E.2.8.2).
const MAX_CHANNELS: usize = 16;
/// Where each rematrixing band starts, and where the last would end (tables 6.25 to 6.28).
pub(crate) const REMATRIX_EDGES: [usize; 5] = [13, 25, 37, 61, 253];

/// What the host asks of the decoder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// How much of the stream's dynamic range control (`dynrng`) to apply: 1 applies it as the
    /// encoder meant, 0 not at all, and values between scale its gains in decibels. The
    /// specification makes applying it the default (6.7.2.1), and so does ffmpeg's decoder.
    pub dynamic_range: f32,
    /// Whether to use heavy compression (`compr`, 6.7.3) where a frame carries it, in place of
    /// `dynrng`.
    pub heavy_compression: bool,
    /// Whether zero-bit mantissas of channels that ask for dither get it (6.3.4); without it
    /// they are zero.
    pub dither: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            dynamic_range: 1.0,
            heavy_compression: false,
            dither: true,
        }
    }
}

/// A decoded frame: its audio and what it says about it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame<'a> {
    /// 256 samples per channel for each audio block: 1536 for AC-3 and E-AC-3 frames of six
    /// blocks. Planar, in the order of the bits of [`locations`](Frame::locations), highest
    /// first, a pair's two channels left first; for AC-3 and a single E-AC-3 substream that is
    /// the order of [`Layout::locations`] (table 4.3, then LFE).
    pub audio: FloatBlock<'a>,
    /// The audio coding mode and LFE flag of the frame, or of E-AC-3's independent substream 0.
    pub layout: Layout,
    /// Which channels there are, as a `pieria_headers::ac3::location` mask: the layout's, with
    /// those E-AC-3's dependent substreams add.
    pub locations: u16,
    /// `dialnorm`: how far below full scale dialogue sits, 1 to 31 dB; the reserved 0 is given
    /// as 31, as 4.4.2.8 says. The decoder doesn't apply it; the host's volume should (6.6).
    pub dialnorm: u8,
    /// `dialnorm2`, for dual mono's second channel.
    pub dialnorm2: Option<u8>,
}

/// Decodes AC-3 and E-AC-3 sync frames one at a time, keeping the overlap between them. Frames
/// come from a raw stream or a container, where a Matroska block or an MP4 sample holds one
/// (annex F); each call says how many bytes it took, so a buffer of several decodes in turn.
///
/// An E-AC-3 stream may hold several substreams in each stretch of time (E.2.8): independent
/// substream 0, which an AC-3 frame can stand for, then the dependent substreams that add or
/// replace channels, then further programmes. A call decodes substream 0 with its dependent
/// substreams, as one frame of up to 16 channels, and steps over the other programmes.
#[derive(Debug, Clone)]
pub struct Decoder {
    options: Options,
    imdct: Imdct,
    state: Box<State>,
    /// The frame being decoded, then [`PADDING`] zero bytes.
    frame: Vec<u8>,
    /// Each set's coefficients for the block being decoded.
    coefficients: Box<[[f32; BINS]; SETS]>,
    /// The mantissas of every block of the sets that use E-AC-3's adaptive hybrid transform.
    planes: Box<[Planes; SETS]>,
    /// Each output channel's second half of its last transform.
    delay: Box<[[f32; BLOCK]; MAX_CHANNELS]>,
    /// The channels `delay` belongs to, as a location mask.
    locations: Option<u16>,
    /// The decoded frame, planar.
    samples: Vec<f32>,
    /// Where each block of the last frame started, in bits, and where the last ended.
    block_bits: [usize; BLOCKS + 1],
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new(Options::default())
    }
}

impl Decoder {
    /// A decoder with `options`.
    pub fn new(options: Options) -> Self {
        Self {
            options,
            imdct: Imdct::new(),
            state: Box::default(),
            frame: Vec::new(),
            coefficients: Box::new([[0.0; BINS]; SETS]),
            planes: Box::new([[[0.0; BINS]; aht::BLOCKS]; SETS]),
            delay: Box::new([[0.0; BLOCK]; MAX_CHANNELS]),
            locations: None,
            samples: Vec::new(),
            block_bits: [0; BLOCKS + 1],
        }
    }

    /// Where each of the last decoded frame's audio blocks starts, in bits from the start of the
    /// frame, and where the last one ends (repeated for the blocks an E-AC-3 frame of fewer than
    /// six doesn't have): for tools that inspect or edit a stream's block fields, such as the
    /// test files' maker. For E-AC-3, the frame is independent substream 0's.
    pub fn block_bits(&self) -> [usize; 7] {
        self.block_bits
    }

    /// Forgets the overlap with the frame before, as after a seek.
    pub fn reset(&mut self) {
        self.locations = None;
    }

    /// Decodes the sync frame `data` starts with, and for E-AC-3 the substreams that go with it,
    /// and says how many bytes they took. A frame whose CRCs don't match, or that breaks the
    /// format's rules, is an error the caller can skip, as is an E-AC-3 substream other than
    /// independent substream 0 at the start of `data`; running out of data, in the frame or in
    /// a substream after it, is [`Error::Truncated`]. Bit stream identifications other than 0
    /// to 8 and 11 to 16 are [`Error::Unsupported`].
    pub fn decode(&mut self, data: &[u8]) -> Result<(Frame<'_>, usize), Error> {
        let unit = Unit::find(data)?;
        self.decode_unit(data, &unit)
    }

    /// Decodes the frames `unit` found at the start of `data`, as [`Decoder::decode`] does
    /// after finding them.
    pub(crate) fn decode_found(
        &mut self,
        data: &[u8],
        unit: &Unit,
    ) -> Result<(Frame<'_>, usize), Error> {
        self.decode_unit(data, unit)
    }

    /// Trades the buffer the last decoded frame's samples are in for `other`, so they can be
    /// kept without a copy; the next frame decodes into what was `other`.
    pub(crate) fn swap_samples(&mut self, other: &mut Vec<f32>) {
        std::mem::swap(&mut self.samples, other);
    }
}

/// How many bytes [`Decoder::decode`] would take from the start of `data` if it decoded: the
/// sync frame there and, for E-AC-3, the substreams that go with it, found from their headers
/// alone. For splitting a raw stream into what each call decodes, as reading ahead does.
pub fn frame_len(data: &[u8]) -> Result<usize, Error> {
    Ok(Unit::find(data)?.len)
}

/// A `dialnorm` code as decibels below full scale: the reserved 0 stands for 31 (4.4.2.8).
fn dialogue(code: u8) -> u8 {
    if code == 0 { 31 } else { code }
}

/// Each block's dynamic range gains: the first channel's, and dual mono's second channel's.
type Gains = [[f32; 2]; BLOCKS];

/// One frame's blocks being decoded into coefficients.
struct Blocks<'a> {
    options: &'a Options,
    header: &'a Header,
    /// An E-AC-3 frame's audio frame, and what its blocks carry over; `None` for AC-3.
    eac3: Option<(&'a Audfrm, Extra)>,
    state: &'a mut State,
    coefficients: &'a mut [[f32; BINS]; SETS],
    planes: &'a mut [Planes; SETS],
    dither: Dither,
    /// The gains to apply in place of the frame's own, from the dependent substream whose
    /// `dynrng` governs a programme (E.2.8.5); and the gains each block applied.
    imposed: Option<Gains>,
    applied: Gains,
}

impl Blocks<'_> {
    /// Decodes block `index` up to its coefficients, ready for the inverse transform.
    fn decode(&mut self, r: &mut Bits<'_>, index: usize) -> Result<(), Error> {
        let layout = self.header.layout;
        let cx = Context {
            block: index,
            acmod: layout.acmod,
            full: layout.full_bandwidth(),
            lfe: layout.lfe,
            fscod: self.header.fscod,
        };
        match &mut self.eac3 {
            Some((audfrm, extra)) => crate::eac3::parse_block(r, self.state, extra, audfrm, &cx)?,
            None => side::parse(r, self.state, &cx)?,
        }
        self.allocate(&cx)
            .map_err(|what| Error::Invalid { at: r.at(), what })?;
        self.mantissas(r, &cx)?;
        if self.state.coupling.enhanced.is_some() {
            self.enhanced_decouple(&cx);
        } else {
            self.decouple(&cx);
        }
        if layout.acmod == 2 {
            self.rematrix();
        }
        self.spectral_extension(&cx);
        self.dynamic_range(&cx);
        Ok(())
    }

    /// Which sets use E-AC-3's adaptive hybrid transform.
    fn aht(&self) -> [bool; SETS] {
        self.eac3
            .as_ref()
            .map(|(a, _)| a.aht_sets)
            .unwrap_or_default()
    }

    /// Recomputes the bit allocation of every set whose inputs changed (6.2); a set using the
    /// adaptive hybrid transform takes high-efficiency pointers, once, in block 0 (E.2.4.3).
    fn allocate(&mut self, cx: &Context) -> Result<(), &'static str> {
        let aht = self.aht();
        let s = &mut *self.state;
        let active = |set: usize| match set {
            CPL => s.coupling.in_use,
            LFE => cx.lfe,
            ch => ch < cx.full,
        };
        // When every SNR offset is zero, no mantissa has bits (6.2.2.1).
        let silent = s.coarse_snr == 0
            && (0..SETS)
                .filter(|&i| active(i))
                .all(|i| s.sets.get(i).is_some_and(|set| set.fine_snr == 0));
        let in_use: [bool; SETS] = std::array::from_fn(active);
        for (i, set) in s.sets.iter_mut().enumerate() {
            let hybrid = aht.get(i).copied().unwrap_or(false);
            if !set.stale || !in_use.get(i).copied().unwrap_or(false) || hybrid && cx.block > 0 {
                continue;
            }
            set.stale = false;
            if silent {
                set.bap.fill(0);
                continue;
            }
            let channel = allocation::Channel {
                exponents: &set.exponents,
                start: set.start,
                end: set.end,
                fast_gain: FAST_GAIN
                    .get(usize::from(set.fast_gain))
                    .copied()
                    .unwrap_or(0),
                snr_offset: ((i32::from(s.coarse_snr) - 15) * 16 + i32::from(set.fine_snr)) * 4,
                leak: (i == CPL).then_some(s.coupling.leak),
                delta: &set.delta,
            };
            let mut bap = set.bap;
            let table = if hybrid { &HEBAP } else { &BAP };
            allocation::allocate_with(&s.params, &channel, table, &mut bap)?;
            set.bap = bap;
        }
        Ok(())
    }

    /// Reads every channel's mantissas, in the bit stream's order: each full-bandwidth channel,
    /// the coupling channel after the first coupled one, then LFE.
    fn mantissas(&mut self, r: &mut Bits<'_>, cx: &Context) -> Result<(), Error> {
        let aht = self.aht();
        let mut groups = Groups::default();
        let mut coupled = false;
        let order = (0..cx.full.min(MAX_FULL)).chain(cx.lfe.then_some(LFE));
        for ch in order {
            let s = &*self.state;
            let on = self.options.dither && ch != LFE && s.dither.get(ch).copied().unwrap_or(false);
            let hybrid = aht.get(ch).copied().unwrap_or(false);
            self.channel(r, ch, hybrid, &mut groups, on, cx.block)?;
            let s = &*self.state;
            if !coupled
                && s.coupling.in_use
                && s.coupling.channels.get(ch).copied().unwrap_or(false)
            {
                coupled = true;
                let hybrid = aht.get(CPL).copied().unwrap_or(false);
                self.channel(r, CPL, hybrid, &mut groups, false, cx.block)?;
            }
        }
        Ok(())
    }

    /// Reads set `i`'s mantissas into its coefficients: AC-3's, or with the adaptive hybrid
    /// transform all six blocks' in block 0, then each block's from those.
    fn channel(
        &mut self,
        r: &mut Bits<'_>,
        i: usize,
        hybrid: bool,
        groups: &mut Groups,
        dither: bool,
        block: usize,
    ) -> Result<(), Error> {
        let (Some(set), Some(out)) = (self.state.sets.get(i), self.coefficients.get_mut(i)) else {
            return Ok(());
        };
        let dither = dither.then_some(&mut self.dither);
        if !hybrid {
            return mantissa::read(r, set, groups, dither, out);
        }
        let Some(planes) = self.planes.get_mut(i) else {
            return Ok(());
        };
        if block == 0 {
            aht::read(r, set, planes)?;
        }
        aht::coefficients(planes, set, block, dither, out);
        Ok(())
    }
}

mod after;
mod extension;
mod unit;
