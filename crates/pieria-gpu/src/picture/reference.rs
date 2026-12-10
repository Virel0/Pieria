//! The shaders' maths done again on the CPU in 64-bit floats, written from the same
//! specifications: what the tests compare the GPU's pictures with, sample by sample.

use pieria_core::Limits;
use pieria_quality::{Format, Frame};

use super::{Filter, Layout, Settings};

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

/// The filter's weight at distance `x`, as `picture.comp`'s `kernel`.
pub(crate) fn kernel(filter: Filter, x: f64) -> f64 {
    let x = x.abs();
    match filter {
        Filter::Bilinear => (1.0 - x).max(0.0),
        Filter::Bicubic if x < 1.0 => (1.5 * x - 2.5) * x * x + 1.0,
        Filter::Bicubic if x < 2.0 => ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0,
        Filter::Bicubic => 0.0,
    }
}

/// The taps around `p` with the filter stretched `s` times, and their weights, normalised.
fn taps(filter: Filter, p: f64, s: f64) -> Vec<(i64, f64)> {
    let reach = s * match filter {
        Filter::Bilinear => 1.0,
        Filter::Bicubic => 2.0,
    };
    let first = (p - reach).floor() as i64 + 1;
    let last = (p + reach).ceil() as i64 - 1;
    let taps: Vec<(i64, f64)> = (first..=last.max(first))
        .map(|i| (i, kernel(filter, (i as f64 - p) / s)))
        .collect();
    let total: f64 = taps.iter().map(|t| t.1).sum();
    taps.into_iter().map(|(i, w)| (i, w / total)).collect()
}

/// A plane of E' values and its width and height.
pub(crate) struct Plane<'a> {
    pub(crate) values: &'a [f64],
    pub(crate) size: [u32; 2],
}

/// The plane's value at position `p`, in its samples, filtered with the filter stretched `s`
/// times; samples past an edge repeat the edge.
pub(crate) fn sample(plane: &Plane<'_>, filter: Filter, p: [f64; 2], s: [f64; 2]) -> f64 {
    let [w, h] = plane.size.map(i64::from);
    let mut sum = 0.0;
    for (y, wy) in taps(filter, p[1], s[1]) {
        for (x, wx) in taps(filter, p[0], s[0]) {
            let at = (y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize;
            sum += wy * wx * plane.values[at];
        }
    }
    sum
}

/// The source positions the shader samples: each output luma sample's in source luma samples,
/// and each output chroma sample's in source chroma samples, with the filter's stretch.
pub(crate) struct Positions {
    ratio: [f64; 2],
    pub(crate) stretch: [f64; 2],
    from: [f64; 2],
    to: [f64; 2],
}

impl Positions {
    pub(crate) fn new(settings: &Settings) -> Self {
        let ratio =
            [0, 1].map(|a| f64::from(settings.input.size[a]) / f64::from(settings.output.size[a]));
        Self {
            ratio,
            stretch: ratio.map(|r| r.max(1.0)),
            from: settings.input.siting.offset().map(f64::from),
            to: settings.output.siting.offset().map(f64::from),
        }
    }

    /// Output luma sample (x, y) in source luma samples.
    pub(crate) fn luma(&self, o: [u32; 2]) -> [f64; 2] {
        [0, 1].map(|a| (f64::from(o[a]) + 0.5) * self.ratio[a] - 0.5)
    }

    /// Output chroma sample (i, j) in source luma samples.
    pub(crate) fn chroma_in_luma(&self, c: [u32; 2]) -> [f64; 2] {
        [0, 1].map(|a| (f64::from(2 * c[a]) + self.to[a] + 0.5) * self.ratio[a] - 0.5)
    }

    /// A place in source luma samples, in source chroma samples.
    pub(crate) fn in_chroma(&self, p: [f64; 2]) -> [f64; 2] {
        [0, 1].map(|a| (p[a] - self.from[a]) / 2.0)
    }
}

/// A picture's planes as E' values: Y, Cb and Cr.
pub(crate) fn values(layout: &Layout, bytes: &[u8]) -> [Vec<f64>; 3] {
    let [y, cb, cr] = unpack(layout, bytes);
    let codes = Codes::of(layout);
    [
        y.iter().map(|&c| codes.luma_in(c)).collect(),
        cb.iter().map(|&c| codes.chroma_in(c)).collect(),
        cr.iter().map(|&c| codes.chroma_in(c)).collect(),
    ]
}

/// What the shader makes of `input`, a picture as `settings.input` says.
pub(crate) fn run(settings: &Settings, input: &[u8]) -> Vec<u8> {
    let [y, cb, cr] = values(&settings.input, input);
    let to = Codes::of(&settings.output);
    let at = Positions::new(settings);
    let filter = settings.filter;
    let luma = Plane {
        values: &y,
        size: settings.input.size,
    };
    let [w, h] = settings.output.size;
    let mut planes: Planes = [Vec::new(), Vec::new(), Vec::new()];
    for oy in 0..h {
        for ox in 0..w {
            let p = at.luma([ox, oy]);
            planes[0].push(to.luma_out(sample(&luma, filter, p, at.stretch)));
        }
    }
    let size = settings.input.chroma_size();
    let [cw, ch] = settings.output.chroma_size();
    for j in 0..ch {
        for i in 0..cw {
            let q = at.in_chroma(at.chroma_in_luma([i, j]));
            for (k, values) in [(1, &cb), (2, &cr)] {
                let plane = Plane { values, size };
                planes[k].push(to.chroma_out(sample(&plane, filter, q, at.stretch)));
            }
        }
    }
    pack(&settings.output, &planes)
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
