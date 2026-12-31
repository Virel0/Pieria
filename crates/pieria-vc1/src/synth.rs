//! A writer of VC-1 streams for the tests: pictures of random content in the standard's
//! syntax, laid out field by field as its tables give them. It knows nothing of what its
//! streams decode to: the tests compare the decoder's pictures with checksums of what
//! ffmpeg's decoder made of the same streams (`tests/README.md`).
//!
//! Progressive P pictures keep every vector within a quarter-sample square small enough that
//! hybrid prediction never asks for its bit (figure 55), as the first macroblock alone codes
//! a differential; pictures without hybrid prediction code any.

mod blocks;
mod field;
mod frame;
mod layers;
mod macroblocks;
mod start;

use pieria_headers::vc1::{FrameCoding, PictureType, Profile};

/// A bit writer, most significant bit first.
#[derive(Debug, Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    filled: u32,
}

impl Writer {
    /// Writes the low `n` bits of `value`.
    pub(crate) fn put(&mut self, value: u32, n: u32) {
        for i in (0..n).rev() {
            if self.filled == 0 {
                self.bytes.push(0);
            }
            if value >> i & 1 == 1 {
                *self.bytes.last_mut().unwrap() |= 0x80 >> self.filled;
            }
            self.filled = (self.filled + 1) % 8;
        }
    }

    /// Writes one bit.
    pub(crate) fn bit(&mut self, value: bool) {
        self.put(u32::from(value), 1);
    }

    /// Writes a codeword given as its bits.
    pub(crate) fn code(&mut self, bits: &str) {
        for b in bits.bytes() {
            self.bit(b == b'1');
        }
    }

    /// Writes symbol `symbol` of the table `codes` with lengths `lens`.
    pub(crate) fn symbol<C: Copy + Into<u32>>(&mut self, codes: &[C], lens: &[u8], symbol: usize) {
        self.put(codes[symbol].into(), u32::from(lens[symbol]));
    }

    /// Writes `count` ones and, unless that is `most`, a zero.
    pub(crate) fn ones(&mut self, count: u32, most: u32) {
        for _ in 0..count {
            self.bit(true);
        }
        if count < most {
            self.bit(false);
        }
    }

    /// Ends the data with a one and zeros to a whole byte (annex E.3).
    pub(crate) fn stop(&mut self) {
        self.bit(true);
        self.filled = 0;
    }

    /// Pads with zeros to a whole byte.
    pub(crate) fn align(&mut self) {
        self.filled = 0;
    }
}

/// A source of numbers that looks random and is the same every run.
#[derive(Debug, Clone)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    /// A number below `n`.
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.next() % n.max(1)
    }

    /// True once in `n` times.
    pub(crate) fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }
}

/// What a test stream is made with.
#[derive(Debug, Clone)]
pub(crate) struct Config {
    pub(crate) profile: Profile,
    /// The coded size in samples.
    pub(crate) size: (u32, u32),
    pub(crate) seed: u64,
    pub(crate) loop_filter: bool,
    pub(crate) overlap: bool,
    pub(crate) vstransform: bool,
    pub(crate) fast_uv_mc: bool,
    pub(crate) extended_mv: bool,
    pub(crate) dquant: u8,
    pub(crate) quantizer: u8,
    /// `RANGERED` (Main).
    pub(crate) range_reduction: bool,
    /// `MAXBFRAMES` (Simple and Main): above 0 where the stream has B pictures.
    pub(crate) max_b_frames: u8,
    /// `INTERLACE` (Advanced).
    pub(crate) interlace: bool,
    /// `RANGE_MAPY` and `RANGE_MAPUV` (Advanced).
    pub(crate) range_map: [Option<u8>; 2],
    /// How the Advanced profile's frames are coded.
    pub(crate) fcm: FrameCoding,
    /// The quantizer index each picture takes; 0 for one chosen at random.
    pub(crate) pqindex: u8,
    /// Whether slices are cut (Advanced).
    pub(crate) slices: bool,
    /// `REFDIST_FLAG`, `EXTENDED_DMV` and `PULLDOWN` (Advanced, streams of field pictures).
    pub(crate) refdist: bool,
    pub(crate) extended_dmv: bool,
    pub(crate) pulldown: bool,
    /// Whether a stream of field pictures has frames coded otherwise among them.
    pub(crate) mix: bool,
    /// Whether slices of field pictures repeat the picture header (`PIC_HEADER_FLAG`).
    pub(crate) repeat_headers: bool,
}

impl Config {
    /// A plain stream of `profile` and `size`.
    pub(crate) fn new(profile: Profile, size: (u32, u32), seed: u64) -> Self {
        Self {
            profile,
            size,
            seed,
            loop_filter: false,
            overlap: false,
            vstransform: false,
            fast_uv_mc: false,
            extended_mv: false,
            dquant: 0,
            quantizer: 0,
            range_reduction: false,
            max_b_frames: 0,
            interlace: false,
            range_map: [None, None],
            fcm: FrameCoding::Progressive,
            pqindex: 0,
            slices: false,
            refdist: false,
            extended_dmv: false,
            pulldown: false,
            mix: false,
            repeat_headers: false,
        }
    }

    /// Macroblocks across and down.
    pub(crate) fn macroblocks(&self) -> (usize, usize) {
        (
            self.size.0.div_ceil(16) as usize,
            self.size.1.div_ceil(16) as usize,
        )
    }

    pub(crate) fn advanced(&self) -> bool {
        self.profile == Profile::Advanced
    }
}

/// A stream as the decoder takes it, a unit at a time: for the Simple and Main profiles annex
/// L's sequence layer and then each frame, for the Advanced profile each BDU after its start
/// code.
pub(crate) fn stream(config: &Config, pictures: &[PictureType]) -> Vec<Vec<u8>> {
    let mut rng = Rng::new(config.seed);
    let mut units = start::start(config, pictures.len());
    // Whether the last anchor was range reduced, and how it was coded.
    let mut anchor = (false, config.fcm);
    for (n, &kind) in pictures.iter().enumerate() {
        units.extend(layers::picture(config, kind, n, &mut anchor, &mut rng));
    }
    units
}

/// The same stream as a file: annex L's layout (which ffmpeg reads as `vc1test`) for the
/// Simple and Main profiles, annex E's byte stream for the Advanced profile.
pub(crate) fn file(config: &Config, units: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    if config.advanced() {
        for unit in units {
            out.extend([0, 0, 1]);
            out.extend(unit);
        }
        return out;
    }
    out.extend(&units[0]);
    for (n, frame) in units.iter().enumerate().skip(1) {
        out.extend((frame.len() as u32).to_le_bytes());
        out.extend((n as u32 * 40).to_le_bytes());
        out.extend(frame);
    }
    out
}

/// `payload` with emulation prevention bytes put in (annex E.3).
pub(crate) fn escaped(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    let mut zeros = 0;
    for &b in payload {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}
