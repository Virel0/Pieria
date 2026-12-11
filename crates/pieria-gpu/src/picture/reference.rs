//! The shaders' maths done again on the CPU in 64-bit floats, written from the same
//! specifications: what the tests compare the GPU's pictures with, sample by sample.

use pieria_core::Limits;
use pieria_quality::{Format, Frame};

use super::colour::{C1, C2, C3, Eetf, M1, M2, bt2020_to_bt709, hlg_gamma, pq_inverse};
use super::{ASSUMED_PEAK, Colour, Filter, Layout, Matrix, Settings, Transfer};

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
    pub(crate) ratio: [f64; 2],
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

/// PQ's EOTF: a PQ value from 0 to 1 as light, 1 being 10,000 cd/m2.
pub(crate) fn pq_eotf(e: f64) -> f64 {
    let p = e.clamp(0.0, 1.0).powf(1.0 / M2);
    ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// HLG's inverse OETF: an HLG value as scene light from 0 to 1 (BT.2100 table 5).
pub(crate) fn hlg_scene(e: f64) -> f64 {
    let a: f64 = 0.178_832_77;
    let b = 1.0 - 4.0 * a;
    let c = 0.5 - a * (4.0 * a).ln();
    let e = e.clamp(0.0, 1.0);
    if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - c) / a).exp() + b) / 12.0
    }
}

/// BT.2390's EETF on a PQ value.
pub(crate) fn eetf(eetf: &Eetf, e: f64) -> f64 {
    let e1 = ((e - eetf.black) / (eetf.white - eetf.black)).clamp(0.0, 1.0);
    let ks = eetf.knee;
    let e2 = if e1 >= ks && ks < 1.0 {
        let t = (e1 - ks) / (1.0 - ks);
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * ks
            + (t3 - 2.0 * t2 + t) * (1.0 - ks)
            + (-2.0 * t3 + 3.0 * t2) * eetf.max_lum
    } else {
        e1
    };
    let e3 = e2 + eetf.min_lum * (1.0 - e2).powi(4);
    e3 * (eetf.white - eetf.black) + eetf.black
}

/// Y'CbCr as R'G'B' with `matrix`.
fn to_rgb(y: f64, [cb, cr]: [f64; 2], matrix: Matrix) -> [f64; 3] {
    let [kr, kb] = matrix.coefficients();
    let r = y + 2.0 * (1.0 - kr) * cr;
    let b = y + 2.0 * (1.0 - kb) * cb;
    [r, (y - kr * r - kb * b) / (1.0 - kr - kb), b]
}

/// R'G'B' as Y'CbCr with `matrix`.
fn to_ycc([r, g, b]: [f64; 3], matrix: Matrix) -> [f64; 3] {
    let [kr, kb] = matrix.coefficients();
    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
    [
        y,
        (b - y) / (2.0 * (1.0 - kb)),
        (r - y) / (2.0 * (1.0 - kr)),
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// HDR R'G'B' (BT.2020) as linear BT.709 RGB for an SDR display whose white is `target`.
pub(crate) fn tone_map(rgb: [f64; 3], transfer: Transfer, eetf: &Eetf, target: f64) -> [f64; 3] {
    const BT2020_Y: [f64; 3] = [0.2627, 0.6780, 0.0593];
    let mut light = match transfer {
        Transfer::Pq => rgb.map(pq_eotf),
        Transfer::Hlg => {
            let scene = rgb.map(hlg_scene);
            let ys = dot(scene, BT2020_Y);
            let gain = if ys > 0.0 {
                ys.powf(hlg_gamma(ASSUMED_PEAK) - 1.0)
            } else {
                0.0
            };
            scene.map(|e| e * gain * ASSUMED_PEAK / 10_000.0)
        }
    };
    let y1 = dot(light, BT2020_Y);
    if y1 > 0.0 {
        let scale = pq_eotf(self::eetf(eetf, pq_inverse(y1))) / y1;
        light = light.map(|l| l * scale);
    }
    let sdr = bt2020_to_bt709().map(|row| dot(row, light) * 10_000.0 / target);
    let y = (dot(light, BT2020_Y) * 10_000.0 / target).clamp(0.0, 1.0);
    let keep = sdr.iter().fold(1.0f64, |keep, &c| {
        if c > 1.0 {
            keep.min((1.0 - y) / (c - y))
        } else if c < 0.0 {
            keep.min(y / (y - c))
        } else {
            keep
        }
    });
    sdr.map(|c| (y + keep * (c - y)).clamp(0.0, 1.0))
}

/// Input E'Y, E'Cb and E'Cr as the output's, as `colour` says.
pub(crate) fn convert(colour: &Colour, y: f64, c: [f64; 2]) -> [f64; 3] {
    match *colour {
        Colour::Keep => [y, c[0], c[1]],
        Colour::Matrix { from, to } => to_ycc(to_rgb(y, c, from), to),
        Colour::ToneMap {
            transfer,
            light,
            target,
        } => {
            let [black, white] = match transfer {
                Transfer::Pq => light.range(target),
                Transfer::Hlg => [0.0, ASSUMED_PEAK],
            };
            let eetf = Eetf::new(black, white, 0.0, target);
            let rgb = to_rgb(y, c, Matrix::Bt2020).map(|v| v.clamp(0.0, 1.0));
            let linear = tone_map(rgb, transfer, &eetf, target);
            to_ycc(linear.map(|l| l.powf(1.0 / 2.4)), Matrix::Bt709)
        }
    }
}

/// What the shader makes of `input`, a picture as `settings.input` says.
pub(crate) fn run(settings: &Settings, input: &[u8]) -> Vec<u8> {
    let [y, cb, cr] = values(&settings.input, input);
    let to = Codes::of(&settings.output);
    let at = Positions::new(settings);
    let filter = settings.filter;
    let keep = settings.colour == Colour::Keep;
    let luma = Plane {
        values: &y,
        size: settings.input.size,
    };
    let size = settings.input.chroma_size();
    let chroma = |q: [f64; 2], s: [f64; 2]| {
        [&cb, &cr].map(|values| sample(&Plane { values, size }, filter, q, s))
    };
    let chroma_stretch = at.ratio.map(|r| (r / 2.0).max(1.0));
    let [w, h] = settings.output.size;
    let mut planes: Planes = [Vec::new(), Vec::new(), Vec::new()];
    for oy in 0..h {
        for ox in 0..w {
            let p = at.luma([ox, oy]);
            let mut e = sample(&luma, filter, p, at.stretch);
            if !keep {
                e = convert(&settings.colour, e, chroma(at.in_chroma(p), chroma_stretch))[0];
            }
            planes[0].push(to.luma_out(e));
        }
    }
    let luma_stretch = at.ratio.map(|r| (r * 2.0).max(1.0));
    let [cw, ch] = settings.output.chroma_size();
    for j in 0..ch {
        for i in 0..cw {
            let place = at.chroma_in_luma([i, j]);
            let mut c = chroma(at.in_chroma(place), at.stretch);
            if !keep {
                let e = sample(&luma, filter, place, luma_stretch);
                let [_, cb, cr] = convert(&settings.colour, e, c);
                c = [cb, cr];
            }
            planes[1].push(to.chroma_out(c[0]));
            planes[2].push(to.chroma_out(c[1]));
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

/// How many samples of two pictures of `layout` differ by more than one code value.
pub(crate) fn over_one(layout: &Layout, a: &[u8], b: &[u8]) -> usize {
    let (a, b) = (unpack(layout, a), unpack(layout, b));
    a.iter()
        .zip(&b)
        .map(|(a, b)| a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 1).count())
        .sum()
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
