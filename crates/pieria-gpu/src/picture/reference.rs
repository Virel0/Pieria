//! The shaders' maths done again on the CPU in 64-bit floats, written from the same
//! specifications: what the tests compare the GPU's pictures with, sample by sample.

use pieria_core::Limits;
use pieria_quality::{Format, Frame};

use super::{Layout, Settings};

/// A picture's Y, Cb and Cr planes as code values (0 to 1023 at 10 bits).
pub(crate) type Planes = [Vec<u16>; 3];

fn planes_layout(layout: &Layout) -> pieria_quality::Layout {
    let format = if layout.bit_depth > 8 {
        Format::P010
    } else {
        Format::Nv12
    };
    let [w, h] = layout.size;
    pieria_quality::Layout::new(format, w, h, &Limits::default()).unwrap()
}

/// A picture's bytes, NV12 or P010, as planes.
pub(crate) fn unpack(layout: &Layout, bytes: &[u8]) -> Planes {
    let mut frame = Frame::default();
    frame
        .unpack(&planes_layout(layout), bytes, 0, "a picture")
        .unwrap();
    frame.planes
}

/// Planes as a picture's bytes, NV12 or P010.
pub(crate) fn pack(layout: &Layout, planes: &Planes) -> Vec<u8> {
    let shift = if layout.bit_depth > 8 { 6 } else { 0 };
    let mut chroma = Vec::new();
    for (cb, cr) in planes[1].iter().zip(&planes[2]) {
        chroma.push(*cb);
        chroma.push(*cr);
    }
    let samples = planes[0].iter().chain(&chroma).map(|&s| s << shift);
    if layout.bit_depth > 8 {
        samples.flat_map(u16::to_le_bytes).collect()
    } else {
        samples.map(|s| s as u8).collect()
    }
}

/// How a layout's code values stand for E'Y and E'Cb, E'Cr: BT.709's and BT.2100's
/// quantisation, narrow or full range.
#[derive(Clone, Copy)]
pub(crate) struct Codes {
    bits: u32,
    full: bool,
}

impl Codes {
    pub(crate) fn of(layout: &Layout) -> Self {
        Self {
            bits: u32::from(layout.bit_depth),
            full: layout.full_range,
        }
    }

    fn step(self) -> f64 {
        f64::from(1u32 << (self.bits - 8))
    }

    fn max(self) -> f64 {
        f64::from((1u32 << self.bits) - 1)
    }

    pub(crate) fn luma_in(self, code: u16) -> f64 {
        let v = f64::from(code);
        if self.full {
            v / self.max()
        } else {
            (v - 16.0 * self.step()) / (219.0 * self.step())
        }
    }

    pub(crate) fn chroma_in(self, code: u16) -> f64 {
        let v = f64::from(code);
        if self.full {
            (v - f64::from(1u32 << (self.bits - 1))) / self.max()
        } else {
            (v - 128.0 * self.step()) / (224.0 * self.step())
        }
    }

    pub(crate) fn luma_out(self, e: f64) -> u16 {
        let v = if self.full {
            e * self.max()
        } else {
            e * 219.0 * self.step() + 16.0 * self.step()
        };
        (v + 0.5).floor().clamp(0.0, self.max()) as u16
    }

    pub(crate) fn chroma_out(self, e: f64) -> u16 {
        let v = if self.full {
            e * self.max() + f64::from(1u32 << (self.bits - 1))
        } else {
            e * 224.0 * self.step() + 128.0 * self.step()
        };
        (v + 0.5).floor().clamp(0.0, self.max()) as u16
    }
}

/// What the shader makes of `input`, a picture as `settings.input` says.
pub(crate) fn run(settings: &Settings, input: &[u8]) -> Vec<u8> {
    let [y, cb, cr] = unpack(&settings.input, input);
    let from = Codes::of(&settings.input);
    let to = Codes::of(&settings.output);
    let luma = y.iter().map(|&c| to.luma_out(from.luma_in(c))).collect();
    let chroma = |plane: &[u16]| -> Vec<u16> {
        plane
            .iter()
            .map(|&c| to.chroma_out(from.chroma_in(c)))
            .collect()
    };
    pack(&settings.output, &[luma, chroma(&cb), chroma(&cr)])
}

/// The largest difference between two pictures of `layout`, plane by plane, in code values.
pub(crate) fn largest_difference(layout: &Layout, a: &[u8], b: &[u8]) -> [u16; 3] {
    let (a, b) = (unpack(layout, a), unpack(layout, b));
    [0, 1, 2].map(|p| {
        a[p].iter()
            .zip(&b[p])
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0)
    })
}

/// A picture of `layout` whose samples come from a simple generator seeded with `seed`, so
/// every code value turns up, out-of-range ones included.
pub(crate) fn noise(layout: &Layout, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    let top = (1u32 << layout.bit_depth) - 1;
    let [w, h] = layout.size;
    let [cw, ch] = layout.chroma_size();
    let mut sample = |_| (next() % (top + 1)) as u16;
    let planes = [
        (0..w * h).map(&mut sample).collect(),
        (0..cw * ch).map(&mut sample).collect(),
        (0..cw * ch).map(&mut sample).collect(),
    ];
    pack(layout, &planes)
}
