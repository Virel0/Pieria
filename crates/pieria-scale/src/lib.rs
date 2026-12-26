//! Scaling 4:2:0 pictures on the processor, from 8 or 10 bits a sample to 8, for machines
//! without a GPU to do it (`docs/decisions/processor-scaling.md`).
//!
//! A [`Scaler`] makes the pictures `pieria-gpu`'s picture shader makes of the same settings, as
//! far as colours are kept: the same filters, stretched by the ratio when a picture shrinks, at
//! the same places, with edges that repeat their last sample. The shader works in floats, and
//! this in integers, so a sample that falls near the middle between two values may come out one
//! apart.
//!
//! A row of the output is made in two steps: the source's rows around it are filtered down into
//! one row, which is then filtered across. In between, samples have 14 bits, a sign and the room
//! a filter's overshoot takes.

#![deny(unsafe_code)]

mod plain;
#[allow(unsafe_code)]
mod simd;
mod taps;
#[cfg(feature = "twins")]
#[doc(hidden)]
pub mod twins;

use pieria_core::{Error, Limits};

use simd::Level;
use taps::{Along, MOST, PAD, Taps};

/// The largest width or height a picture may have, in samples, as the picture shader's.
pub const MAX_SIDE: u32 = 16_384;

/// The most a picture may shrink along either axis, as the picture shader's.
pub const MAX_SHRINK: u32 = 8;

/// How samples are resampled, as `pieria_gpu::picture::Filter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    /// A triangle of radius 1.
    Bilinear,
    /// Catmull-Rom's cubic, of radius 2.
    #[default]
    Bicubic,
}

/// The pictures that come in and those to put out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// The width and height of the pictures given, in luma samples.
    pub input: [u32; 2],
    /// Those of the pictures to put out, at 8 bits a sample.
    pub output: [u32; 2],
    /// The bits a sample has in the pictures given: 8 (NV12) or 10 (P010).
    pub depth: u8,
    /// Whether samples use the full range of their values, in both.
    pub full_range: bool,
    /// How far right of and below the first luma sample of a block its chroma sample sits, in
    /// luma samples, in the pictures given and in those to put out.
    pub siting: [[f32; 2]; 2],
    /// The filter.
    pub filter: Filter,
}

/// One plane's way from the source's samples to the output's.
#[derive(Debug, Clone)]
struct Plane {
    /// The samples in a row of the source, counting Cb and Cr each, and its rows.
    size: [usize; 2],
    rows: Taps,
    columns: Taps,
    /// Added before the last shift: half a step, and where the range's middle moves.
    bias: i32,
    /// 1 for luma, 2 for Cb and Cr in turn.
    channels: usize,
}

/// Scales pictures of one shape into those of another, one at a time.
#[derive(Debug, Clone)]
pub struct Scaler {
    planes: [Plane; 2],
    /// The bytes a sample takes in the source.
    bytes: usize,
    /// The bytes of a picture given, and of one put out.
    sizes: [usize; 2],
    level: Level,
    scratch: Scratch,
}

/// The rows between the steps.
#[derive(Debug, Clone)]
struct Scratch {
    /// A row filtered down.
    down: Vec<i16>,
    /// The same as filters across read it: a channel at a time, its edges repeated.
    padded: Vec<i16>,
    /// A channel of an output row.
    across: Vec<u8>,
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

impl Scaler {
    /// A scaler for pictures as `settings` say, given and put out, if `limits` allow them.
    pub fn new(settings: &Settings, limits: &Limits) -> Result<Self, Error> {
        Self::at(simd::level(), settings, limits)
    }

    fn at(level: Level, settings: &Settings, limits: &Limits) -> Result<Self, Error> {
        let [input, output] = [settings.input, settings.output];
        let mut sides = input.into_iter().chain(output);
        if !matches!(settings.depth, 8 | 10) || sides.any(|s| s == 0 || s > MAX_SIDE) {
            return Err(invalid("a picture's size or depth"));
        }
        let mut sited = settings.siting.into_iter().flatten();
        if !sited.all(|s| (0.0..=1.0).contains(&s)) {
            return Err(invalid("a place for chroma samples"));
        }
        if (input.iter().zip(output)).any(|(&i, o)| i > o * MAX_SHRINK) {
            return Err(Error::Unsupported {
                at: 0,
                what: "a picture that shrinks more than eight times",
            });
        }
        let bytes = if settings.depth > 8 { 2 } else { 1 };
        let samples = |[w, h]: [u32; 2]| {
            let [w, h, cw, ch] = [w, h, w.div_ceil(2), h.div_ceil(2)].map(u64::from);
            w * h + 2 * cw * ch
        };
        let sizes = [
            limits.allocation(samples(input) * bytes as u64, 0)?,
            limits.allocation(samples(output), 0)?,
        ];
        let [from, to] = [input, output].map(|[w, _]| w.next_multiple_of(2) as usize);
        Ok(Self {
            planes: [plane(settings, false), plane(settings, true)],
            bytes,
            sizes,
            level,
            scratch: Scratch {
                down: vec![0; from],
                padded: vec![0; from + 2 * PAD],
                across: vec![0; to],
            },
        })
    }

    /// Puts `picture`, scaled, in `out`, whatever that held.
    pub fn picture(&mut self, picture: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        let [given, put_out] = self.sizes;
        if picture.len() != given {
            return Err(invalid("a picture of another size than the scaler's"));
        }
        out.resize(put_out, 0);
        let (mut source, mut target) = (picture, out.as_mut_slice());
        for plane in &self.planes {
            let [width, height] = plane.size;
            let (samples, rest) = source.split_at(width * height * self.bytes);
            source = rest;
            let bytes = plane.columns.len() * plane.channels * plane.rows.len();
            let (rows, rest) = target.split_at_mut(bytes);
            target = rest;
            plane.scale((samples, self.bytes), rows, &mut self.scratch, self.level);
        }
        Ok(())
    }
}

/// The way of luma, or of `chroma`.
fn plane(settings: &Settings, chroma: bool) -> Plane {
    let Settings { input, output, .. } = *settings;
    let [[from_x, from_y], [to_x, to_y]] = settings.siting;
    let sized = |s: u32| if chroma { s.div_ceil(2) } else { s };
    let along = |input: u32, output: u32, siting: [f32; 2]| Along {
        source: sized(input) as usize,
        count: sized(output) as usize,
        ratio: f64::from(input) / f64::from(output),
        siting: chroma.then_some(siting.map(f64::from)),
    };
    // What a source value counts for in the output's, and how far the range's middle moves.
    let (gain, moved) = match (settings.depth > 8, settings.full_range) {
        (false, _) => (1.0, 0.0),
        (true, false) => (0.25, 0.0),
        (true, true) if chroma => (255.0 / 1023.0, 128.0 - 512.0 * 255.0 / 1023.0),
        (true, true) => (255.0 / 1023.0, 0.0),
    };
    let steps = f64::from(1u32 << (settings.depth - 8));
    let channels = if chroma { 2 } else { 1 };
    let columns = along(input[0], output[0], [from_x, to_x]);
    let rows = along(input[1], output[1], [from_y, to_y]);
    let one = f64::from(plain::ONE);
    Plane {
        size: [columns.source * channels, rows.source],
        rows: Taps::new(&rows, settings.filter, one, 2),
        columns: Taps::across(&columns, settings.filter, one * gain * steps),
        bias: ((0.5 + moved) * f64::from(1 << plain::ACROSS)).round() as i32,
        channels,
    }
}

impl Plane {
    /// Scales `source`, samples of `bytes` each, into `out`.
    fn scale(
        &self,
        (source, bytes): (&[u8], usize),
        out: &mut [u8],
        scratch: &mut Scratch,
        level: Level,
    ) {
        let [width, height] = self.size;
        let wide = self.columns.len();
        let row = |y: i32| {
            let y = usize::try_from(y).unwrap_or(0).min(height - 1);
            let at = y * width * bytes;
            source.get(at..at + width * bytes).unwrap_or_default()
        };
        let Scratch {
            down,
            padded,
            across,
        } = scratch;
        let down = down.get_mut(..width).unwrap_or_default();
        for (y, out) in out.chunks_exact_mut(wide * self.channels).enumerate() {
            let (first, weights) = self.rows.at(y);
            let mut rows = [&[][..]; MOST];
            for (at, y) in rows.iter_mut().zip(first..).take(weights.len()) {
                *at = row(y);
            }
            let rows = rows.get(..weights.len()).unwrap_or_default();
            simd::down(level, rows, weights, bytes == 2, down);
            if self.channels == 1 {
                pad(down.iter(), width, padded);
                simd::across(level, padded, &self.columns, self.bias, out);
                continue;
            }
            for channel in 0..2 {
                pad(down.iter().skip(channel).step_by(2), width / 2, padded);
                let across = across.get_mut(..wide).unwrap_or_default();
                simd::across(level, padded, &self.columns, self.bias, across);
                for (at, s) in out.iter_mut().skip(channel).step_by(2).zip(across) {
                    *at = *s;
                }
            }
        }
    }
}

/// Puts a row's `count` samples in `out` from [`PAD`] on, with [`PAD`] of the edge's on both
/// sides.
fn pad<'a>(row: impl Iterator<Item = &'a i16>, count: usize, out: &mut [i16]) {
    let Some((left, rest)) = out.split_at_mut_checked(PAD) else {
        return;
    };
    let Some((within, right)) = rest.split_at_mut_checked(count) else {
        return;
    };
    for (at, s) in within.iter_mut().zip(row) {
        *at = *s;
    }
    left.fill(within.first().copied().unwrap_or(0));
    let last = within.last().copied().unwrap_or(0);
    right.iter_mut().take(PAD).for_each(|at| *at = last);
}

#[cfg(test)]
mod tests;
