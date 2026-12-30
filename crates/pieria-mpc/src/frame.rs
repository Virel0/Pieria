// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! One frame as its bits give it: each band's quantizer, scale factors and samples for both
//! channels. Parts of it carry over to the next frame, so a decoder keeps one.

/// Subbands of a frame.
pub(crate) const BANDS: usize = 32;
/// Samples of a band in one frame, a channel's; each third of them has its own scale factor.
pub(crate) const SLOTS: usize = 36;
/// Samples of a frame, a channel's.
pub(crate) const FRAME: usize = BANDS * SLOTS;

/// One channel of a band.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Side {
    /// How the samples are quantized: 0 for none there, -1 for noise, up to 17.
    pub(crate) quantizer: i32,
    /// Which of the three scale factors are the same, as the stream's version codes it.
    pub(crate) shared: i32,
    pub(crate) scale: [i32; 3],
    /// Whether the next scale factor is written whole, not as a step (version 8).
    pub(crate) whole: bool,
    pub(crate) samples: [i16; SLOTS],
}

/// One band: left and right, or mid and side.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Band {
    pub(crate) mid_side: bool,
    pub(crate) sides: [Side; 2],
}

impl Band {
    /// Whether either channel has samples in it.
    pub(crate) fn used(&self) -> bool {
        self.sides.iter().any(|side| side.quantizer != 0)
    }
}

/// A frame, and what of it the next one builds on.
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub(crate) bands: Box<[Band; BANDS]>,
    /// How many bands the last frame had (version 8).
    pub(crate) count: usize,
    pub(crate) noise: Noise,
}

impl Default for Frame {
    fn default() -> Self {
        let side = Side {
            quantizer: 0,
            shared: 0,
            scale: [0; 3],
            whole: true,
            samples: [0; SLOTS],
        };
        let band = Band {
            mid_side: false,
            sides: [side; 2],
        };
        Self {
            bands: Box::new([band; BANDS]),
            count: 0,
            noise: Noise::default(),
        }
    }
}

impl Frame {
    /// Leaves every band without samples, as a frame past the file's last has it.
    pub(crate) fn silence(&mut self) {
        for side in self.bands.iter_mut().flat_map(|band| &mut band.sides) {
            side.quantizer = 0;
        }
    }
}

/// The two shift registers whose combination makes the noise that stands in for bands an encoder
/// left out.
#[derive(Debug, Clone)]
pub(crate) struct Noise {
    right: u32,
    left: u32,
}

impl Default for Noise {
    fn default() -> Self {
        Self { right: 1, left: 1 }
    }
}

impl Noise {
    fn next(&mut self) -> u32 {
        let odd = |bits: u32| bits.count_ones() & 1;
        self.right = self.right >> 1 | odd(self.right & 0xF5) << 31;
        self.left = self.left << 1 | odd(self.left >> 25 & 0x63);
        self.right ^ self.left
    }

    /// Fills a band's samples: each is the sum of four random bytes about 0.
    pub(crate) fn fill(&mut self, samples: &mut [i16; SLOTS]) {
        for sample in samples {
            let sum: i16 = self.next().to_be_bytes().map(i16::from).iter().sum();
            *sample = sum - 510;
        }
    }
}
