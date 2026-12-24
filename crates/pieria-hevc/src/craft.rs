//! Streams crafted for the tests: intra pictures in tiles, slices and dependent slice
//! segments, with or without wavefronts, whose coding units are PCM or intra predicted with
//! random modes, a quantization parameter change and one coefficient. No encoder at hand
//! writes tiles, dependent slice segments or PCM, so these reach them; ffmpeg decodes them as
//! the reference. The writer chooses syntax elements at random and codes them with the
//! arithmetic encoder of H.265's 9.3.5: it predicts nothing, so what the pictures show is
//! noise, which is all a decoder needs. Inter pictures, whose syntax hangs on far more of what
//! came before, are written by the decoder's parser with its bins drawn at random (`random`).

mod bits;
mod encoder;
mod headers;
pub(crate) mod picker;
mod random;
mod units;

mod tests;

pub(crate) use bits::Writer;
pub(crate) use encoder::Encoder;
pub(crate) use headers::parameter_sets;

/// What a crafted stream is made with.
#[derive(Debug, Clone)]
pub(crate) struct Config {
    /// What its random choices start from.
    pub(crate) seed: u64,
    /// The pictures' size in luma samples, a multiple of 8 each way.
    pub(crate) size: [usize; 2],
    pub(crate) pictures: usize,
    /// `CtbLog2SizeY`, 4 to 6.
    pub(crate) ctb_log2: u32,
    pub(crate) bit_depth: u32,
    /// Tile column widths and row heights in coding tree blocks, none or one of each for no
    /// tiles; or how many columns and rows to space evenly (`uniform`).
    pub(crate) columns: Vec<usize>,
    pub(crate) rows: Vec<usize>,
    pub(crate) uniform: Option<[usize; 2]>,
    pub(crate) wavefront: bool,
    /// One coding tree unit in this many ends its slice segment.
    pub(crate) segment_every: u64,
    /// Whether slice segments after a slice's first may be dependent ones.
    pub(crate) dependent: bool,
    /// One coding unit in this many is PCM; 0 for no PCM at all.
    pub(crate) pcm_every: u64,
    pub(crate) pcm_loop_filter_disabled: bool,
    /// The sample adaptive offset, the deblocking filter, and whether they cross tiles.
    pub(crate) sao: bool,
    pub(crate) deblocking: bool,
    pub(crate) across_tiles: bool,
    /// Whether coding units change the quantization parameter, and at which depth.
    pub(crate) qp_delta_depth: Option<u32>,
    pub(crate) constrained_intra: bool,
    /// Whether slices differ in their deblocking offsets and in whether the filters cross
    /// their boundaries.
    pub(crate) vary_filters: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            seed: 1,
            size: [64, 64],
            pictures: 1,
            ctb_log2: 4,
            bit_depth: 8,
            columns: Vec::new(),
            rows: Vec::new(),
            uniform: None,
            wavefront: false,
            segment_every: 0,
            dependent: false,
            pcm_every: 0,
            pcm_loop_filter_disabled: false,
            sao: false,
            deblocking: true,
            across_tiles: true,
            qp_delta_depth: None,
            constrained_intra: false,
            vary_filters: false,
        }
    }
}

/// A small generator of the choices: xorshift, the same on every machine.
#[derive(Debug, Clone)]
pub(crate) struct Random(pub(crate) u64);

impl Random {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number below `n`.
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 20) % n
    }

    /// True once in `n` times; never for 0.
    pub(crate) fn one_in(&mut self, n: u64) -> bool {
        n != 0 && self.below(n) == 0
    }
}

/// The stream `config` describes, as an Annex B byte stream.
pub(crate) fn stream(config: &Config) -> Vec<u8> {
    let mut out = Vec::new();
    let mut random = Random(config.seed.max(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    for unit in headers::parameter_sets(config) {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&unit);
    }
    for _ in 0..config.pictures {
        for unit in units::picture(config, &mut random) {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(&unit);
        }
    }
    out
}
