//! Decoding whole sync frames: the header and both CRCs, then six audio blocks, each through bit
//! allocation, mantissas, decoupling, rematrixing, dynamic range and the inverse transform
//! (ETSI TS 102 366, clause 5).

use pieria_core::Error;
pub use pieria_core::audio::FloatBlock;
use pieria_headers::ac3::{SyncFrame, parse_syncframe};

use crate::allocation::{self, BINS};
use crate::bits::{Bits, PADDING};
use crate::bsi::{self, Header};
use crate::crc::{crc16, first_part};
use crate::imdct::{BLOCK, Imdct};
use crate::layout::Layout;
use crate::mantissa::{self, Dither, Groups};
use crate::side::{self, Context};
use crate::state::{CPL, LFE, MAX_FULL, SETS, State};
use crate::tables::FAST_GAIN;

/// Blocks per frame, and samples per channel a frame decodes to.
const BLOCKS: usize = 6;
/// Samples per channel in a frame.
pub const FRAME_SAMPLES: usize = BLOCKS * BLOCK;
/// The most channels: five full-bandwidth and LFE.
const MAX_CHANNELS: usize = 6;
/// Where each rematrixing band starts, and where the last would end (tables 6.25 to 6.28).
const REMATRIX_EDGES: [usize; 5] = [13, 25, 37, 61, 253];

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
    /// 1536 samples per channel, planar, in the order of [`Layout::locations`].
    pub audio: FloatBlock<'a>,
    /// Which channel is which.
    pub layout: Layout,
    /// `dialnorm`: how far below full scale dialogue sits, 1 to 31 dB; the reserved 0 is given
    /// as 31, as 4.4.2.8 says. The decoder doesn't apply it; the host's volume should (6.6).
    pub dialnorm: u8,
    /// `dialnorm2`, for dual mono's second channel.
    pub dialnorm2: Option<u8>,
}

/// Decodes AC-3 sync frames one at a time, keeping the overlap between them. Frames come from
/// a raw stream or a container, where a Matroska block or an MP4 sample holds one (annex F);
/// each call says how many bytes its frame took, so a buffer of several decodes in turn.
#[derive(Debug, Clone)]
pub struct Decoder {
    options: Options,
    imdct: Imdct,
    state: Box<State>,
    /// The frame being decoded, then [`PADDING`] zero bytes.
    frame: Vec<u8>,
    /// Each set's coefficients for the block being decoded.
    coefficients: Box<[[f32; BINS]; SETS]>,
    /// Each output channel's second half of its last transform.
    delay: Box<[[f32; BLOCK]; MAX_CHANNELS]>,
    /// The layout `delay` belongs to.
    layout: Option<Layout>,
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
            delay: Box::new([[0.0; BLOCK]; MAX_CHANNELS]),
            layout: None,
            samples: Vec::new(),
            block_bits: [0; BLOCKS + 1],
        }
    }

    /// Where each of the last decoded frame's six audio blocks starts, in bits from the start of
    /// the frame, and where the last one ends: for tools that inspect or edit a stream's block
    /// fields, such as the test files' maker.
    pub fn block_bits(&self) -> [usize; 7] {
        self.block_bits
    }

    /// Forgets the overlap with the frame before, as after a seek.
    pub fn reset(&mut self) {
        self.layout = None;
    }

    /// Decodes the sync frame `data` starts with and says how many bytes it took. A frame
    /// whose CRCs don't match, or that breaks the format's rules, is an error the caller can
    /// skip; running out of data is [`Error::Truncated`]. E-AC-3 frames are
    /// [`Error::Unsupported`].
    pub fn decode(&mut self, data: &[u8]) -> Result<(Frame<'_>, usize), Error> {
        let ac3 = match parse_syncframe(data)? {
            SyncFrame::Ac3(f) => f,
            SyncFrame::Eac3(_) => {
                return Err(Error::Unsupported {
                    at: 5,
                    what: "E-AC-3, which this decoder doesn't decode",
                });
            }
        };
        let size = ac3.size;
        let frame = data.get(..size).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        self.frame.clear();
        self.frame.extend_from_slice(frame);
        self.frame.extend_from_slice(&[0; PADDING]);
        let split = first_part(size);
        let crc = |range: std::ops::Range<usize>| crc16(self.frame.get(range).unwrap_or_default());
        if crc(2..split) != 0 {
            return Err(Error::Invalid {
                at: 2,
                what: "an AC-3 frame whose first CRC doesn't match",
            });
        }
        if crc(split..size) != 0 {
            return Err(Error::Invalid {
                at: (size - 2) as u64,
                what: "an AC-3 frame whose second CRC doesn't match",
            });
        }
        let mut r = Bits::new(&self.frame, size);
        let header = bsi::parse(&ac3, &mut r)?;
        if self.layout != Some(header.layout) {
            *self.delay = [[0.0; BLOCK]; MAX_CHANNELS];
            self.layout = Some(header.layout);
        }
        let channels = header.layout.channels();
        self.samples.resize(channels * FRAME_SAMPLES, 0.0);
        // Dither starts from the frame's two CRC words.
        let word = |at: usize| {
            let bytes = self.frame.get(at..).and_then(<[u8]>::first_chunk::<2>);
            bytes.map_or(0, |b| u16::from_be_bytes(*b))
        };
        let seed = u32::from(word(2)) << 16 | u32::from(word(size - 2));
        let mut blocks = Blocks {
            options: &self.options,
            header: &header,
            state: &mut self.state,
            coefficients: &mut self.coefficients,
            dither: Dither::new(seed),
        };
        *blocks.state = State::default();
        for block in 0..BLOCKS {
            if let Some(at) = self.block_bits.get_mut(block) {
                *at = r.position();
            }
            blocks.decode(&mut r, block)?;
            for (ch, delay) in self.delay.iter_mut().enumerate().take(channels) {
                let set = if ch == header.layout.full_bandwidth() {
                    LFE
                } else {
                    ch
                };
                let short = blocks.state.short.get(set).copied().unwrap_or(false);
                let Some(x) = blocks.coefficients.get(set) else {
                    continue;
                };
                let start = ch * FRAME_SAMPLES + block * BLOCK;
                let out = self
                    .samples
                    .get_mut(start..start + BLOCK)
                    .unwrap_or_default();
                self.imdct.run(x, short && set != LFE, delay, out);
            }
        }
        self.block_bits[BLOCKS] = r.position();
        let audio = FloatBlock {
            sample_rate: header.sample_rate,
            channels: channels as u8,
            len: FRAME_SAMPLES,
            samples: &self.samples,
        };
        let frame = Frame {
            audio,
            layout: header.layout,
            dialnorm: dialogue(header.dialnorm[0]),
            dialnorm2: (header.layout.acmod == 0).then_some(dialogue(header.dialnorm[1])),
        };
        Ok((frame, size))
    }
}

/// A `dialnorm` code as decibels below full scale: the reserved 0 stands for 31 (4.4.2.8).
fn dialogue(code: u8) -> u8 {
    if code == 0 { 31 } else { code }
}

/// One frame's blocks being decoded into coefficients.
struct Blocks<'a> {
    options: &'a Options,
    header: &'a Header,
    state: &'a mut State,
    coefficients: &'a mut [[f32; BINS]; SETS],
    dither: Dither,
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
        side::parse(r, self.state, &cx)?;
        self.allocate(&cx)
            .map_err(|what| Error::Invalid { at: r.at(), what })?;
        self.mantissas(r, &cx)?;
        self.decouple(&cx);
        if layout.acmod == 2 {
            self.rematrix();
        }
        self.dynamic_range(&cx);
        Ok(())
    }

    /// Recomputes the bit allocation of every set whose inputs changed (6.2).
    fn allocate(&mut self, cx: &Context) -> Result<(), &'static str> {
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
            if !set.stale || !in_use.get(i).copied().unwrap_or(false) {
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
            allocation::allocate(&s.params, &channel, &mut bap)?;
            set.bap = bap;
        }
        Ok(())
    }

    /// Reads every channel's mantissas, in the bit stream's order: each full-bandwidth channel,
    /// the coupling channel after the first coupled one, then LFE.
    fn mantissas(&mut self, r: &mut Bits<'_>, cx: &Context) -> Result<(), Error> {
        let s = &*self.state;
        let mut groups = Groups::default();
        let mut coupled = false;
        let dither = self.options.dither;
        let order = (0..cx.full.min(MAX_FULL)).chain(cx.lfe.then_some(LFE));
        for ch in order {
            let (Some(set), Some(out)) = (s.sets.get(ch), self.coefficients.get_mut(ch)) else {
                continue;
            };
            let on = dither && ch != LFE && s.dither.get(ch).copied().unwrap_or(false);
            mantissa::read(r, set, &mut groups, on.then_some(&mut self.dither), out)?;
            if !coupled
                && s.coupling.in_use
                && s.coupling.channels.get(ch).copied().unwrap_or(false)
            {
                coupled = true;
                if let (Some(set), Some(out)) = (s.sets.get(CPL), self.coefficients.get_mut(CPL)) {
                    mantissa::read(r, set, &mut groups, None, out)?;
                }
            }
        }
        Ok(())
    }
}

mod after;
