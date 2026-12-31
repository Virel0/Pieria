//! One plane of a picture, or a pair of chroma's, on its way to another grid of samples.

use crate::plain;
use crate::simd::{self, Level};
use crate::taps::{Along, Grid, MOST, PAD, Taps};
use crate::{Rows, Settings};

/// A plane's way from the source's samples to the output's.
#[derive(Debug, Clone)]
pub(crate) struct Plane {
    /// The samples in a row of the source, counting Cb and Cr each, and its rows.
    pub(crate) size: [usize; 2],
    rows: Taps,
    columns: Taps,
    /// Added before the last shift to 8 bits, or 10: half a step, and where the range's middle
    /// moves.
    bias: i32,
    /// 1 for luma, 2 for Cb and Cr in turn.
    channels: usize,
}

/// The samples of a plane given.
#[derive(Clone, Copy)]
pub(crate) enum Source<'a> {
    /// All of them, a row after another.
    Packed(&'a [u8]),
    /// Asked for a row at a time.
    Rows(&'a dyn Rows),
}

/// Some rows of the output one after another: the first one's number, and their samples. Cb and Cr
/// put out apart have a slice each.
pub(crate) type Band<'a> = (usize, [&'a mut [u8]; 2]);

/// The rows of a [`Source::Rows`] around the one worked on, as they were given: few enough to stay
/// in a processor's nearest caches, where a whole picture would go to memory and back.
#[derive(Debug, Clone)]
pub(crate) struct Held {
    bytes: Vec<u8>,
    /// The row in each place, if any.
    rows: [Option<usize>; MOST],
}

impl Held {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            rows: [None; MOST],
        }
    }

    /// Row `y`'s place among `places`, of `bytes` each.
    fn place(y: usize, places: usize, bytes: usize) -> (usize, std::ops::Range<usize>) {
        let place = y % places.clamp(1, MOST);
        (place, place * bytes..(place + 1) * bytes)
    }

    /// Has row `y` of `picture`, which is `bytes` long, in its place among `places`.
    fn hold(&mut self, picture: &dyn Rows, chroma: bool, y: usize, [places, bytes]: [usize; 2]) {
        let (place, within) = Self::place(y, places, bytes);
        if self.bytes.len() < places * bytes {
            self.bytes.resize(places * bytes, 0);
        }
        let (Some(held), Some(row)) = (self.rows.get_mut(place), self.bytes.get_mut(within)) else {
            return;
        };
        if *held != Some(y) {
            picture.row(chroma, y, row);
            *held = Some(y);
        }
    }
}

/// The rows between the steps.
#[derive(Debug, Clone)]
pub(crate) struct Scratch {
    /// Rows of luma and of chroma given one at a time.
    held: [Held; 2],
    /// A row filtered down.
    down: Vec<i16>,
    /// The same as filters across read it: a channel at a time, its edges repeated.
    padded: Vec<i16>,
    /// The channels of an output row.
    across: [Vec<u8>; 2],
    /// The same with 14 bits a sample, where 10 are put out.
    deep: [Vec<i16>; 2],
}

impl Scratch {
    /// Room for the rows of pictures as `settings` say.
    pub(crate) fn new(settings: &Settings) -> Self {
        let wide = |[wide, _]: [u32; 2]| wide.next_multiple_of(2) as usize;
        let [from, to] = [settings.input, settings.output].map(wide);
        Self {
            held: [Held::new(), Held::new()],
            down: vec![0; from],
            padded: vec![0; from + 2 * PAD],
            across: [(); 2].map(|()| vec![0; to]),
            deep: [Vec::new(), Vec::new()],
        }
    }

    /// Forgets the rows of the picture before.
    pub(crate) fn begin(&mut self) {
        for held in &mut self.held {
            held.rows = [None; MOST];
        }
    }
}

/// How many samples a side of `luma` samples has: half as many of chroma's.
fn sized(luma: u32, chroma: bool) -> usize {
    (if chroma { luma.div_ceil(2) } else { luma }) as usize
}

impl Plane {
    /// The way of the source's luma, or its `chroma`, to 8 bits at the output's own samples.
    pub(crate) fn kept(settings: &Settings, chroma: bool) -> Self {
        // What a source value counts for in the output's, and how far the range's middle moves.
        let steps = f64::from(1u32 << (settings.depth - 8));
        let (gain, moved) = match settings.full_range {
            false => (1.0 / steps, 0.0),
            true => {
                let gain = 255.0 / (256.0 * steps - 1.0);
                let middle = if chroma { 128.0 } else { 0.0 };
                (gain, middle - middle * steps * gain)
            }
        };
        let bias = ((0.5 + moved) * f64::from(1 << plain::ACROSS)).round() as i32;
        Self::new(settings, [chroma; 2], gain * steps, bias)
    }

    /// The way of the source's luma, or its `chroma`, to 10 bits at the output's own samples.
    pub(crate) fn deep(settings: &Settings, chroma: bool) -> Self {
        let steps = f64::from(1u32 << (settings.depth - 8));
        // How many of the output's steps one of the source's is, over the 4 to a step of 8 bits.
        let (gain, moved) = match settings.full_range {
            false => (1.0, 0.0),
            true => {
                let each = 1023.0 / (256.0 * steps - 1.0);
                let middle = if chroma { 1.0 } else { 0.0 };
                (each * steps / 4.0, middle * (512.0 - 128.0 * steps * each))
            }
        };
        let bias = ((0.5 + moved) * f64::from(1 << plain::TEN)).round() as i32;
        Self::new(settings, [chroma; 2], gain, bias)
    }

    /// The way of the source's luma, or its `chroma`, to where the output's luma samples are, or
    /// its chroma samples (`at_chroma`), for [`Plane::row`].
    pub(crate) fn placed(settings: &Settings, chroma: bool, at_chroma: bool) -> Self {
        Self::new(settings, [chroma, at_chroma], 1.0, 0)
    }

    fn new(settings: &Settings, [chroma, at_chroma]: [bool; 2], gain: f64, bias: i32) -> Self {
        let Settings { input, output, .. } = *settings;
        let [[from_x, from_y], [to_x, to_y]] = settings.siting;
        let grid = |chroma: bool, siting: f32| match chroma {
            false => Grid::LUMA,
            true => Grid::chroma(siting),
        };
        let along = |input: u32, output: u32, [from, to]: [f32; 2]| Along {
            source: sized(input, chroma),
            count: sized(output, at_chroma),
            ratio: f64::from(input) / f64::from(output),
            from: grid(chroma, from),
            to: grid(at_chroma, to),
        };
        let channels = if chroma { 2 } else { 1 };
        let columns = along(input[0], output[0], [from_x, to_x]);
        let rows = along(input[1], output[1], [from_y, to_y]);
        let one = f64::from(plain::ONE);
        Self {
            size: [columns.source * channels, rows.source],
            rows: Taps::new(&rows, settings.filter, one, 2),
            columns: Taps::across(&columns, settings.filter, one * gain),
            bias,
            channels,
        }
    }

    /// The samples in a row put out, counting Cb and Cr each, and the rows.
    pub(crate) fn output(&self) -> [usize; 2] {
        [self.columns.len() * self.channels, self.rows.len()]
    }

    /// Filters the rows of `source`, samples of `depth` bits, around output row `y` into one.
    fn down<'s>(
        &self,
        y: usize,
        (source, depth): (Source<'_>, u8),
        ([of_luma, of_chroma], down): (&mut [Held; 2], &'s mut [i16]),
        level: Level,
    ) -> &'s [i16] {
        let [width, height] = self.size;
        let bytes = width * if depth > 8 { 2 } else { 1 };
        let within = |y: i32| usize::try_from(y).unwrap_or(0).min(height - 1);
        let (first, weights) = self.rows.at(y);
        let places = weights.len();
        let chroma = self.channels > 1;
        let held = if chroma { of_chroma } else { of_luma };
        if let Source::Rows(picture) = source {
            for y in (first..).take(places) {
                held.hold(picture, chroma, within(y), [places, bytes]);
            }
        }
        let row = |y: i32| {
            let y = within(y);
            match source {
                Source::Packed(source) => source.get(y * bytes..(y + 1) * bytes),
                Source::Rows(_) => held.bytes.get(Held::place(y, places, bytes).1),
            }
            .unwrap_or_default()
        };
        let down = down.get_mut(..width).unwrap_or_default();
        let mut rows = [&[][..]; MOST];
        for (at, y) in rows.iter_mut().zip(first..).take(weights.len()) {
            *at = row(y);
        }
        let rows = rows.get(..weights.len()).unwrap_or_default();
        simd::down(level, rows, weights, depth, down);
        down
    }

    /// [`Plane::down`] of one `channel` alone, from rows lent by a picture of 8 bits: how many
    /// samples `down` then has, or none if it doesn't lend them all.
    fn down_lent(
        &self,
        y: usize,
        (source, channel): (Source<'_>, usize),
        down: &mut [i16],
        level: Level,
    ) -> Option<usize> {
        let Source::Rows(picture) = source else {
            return None;
        };
        let [width, height] = self.size;
        let wide = width / self.channels;
        let (first, weights) = self.rows.at(y);
        let mut rows = [&[][..]; MOST];
        for (at, y) in rows.iter_mut().zip(first..).take(weights.len()) {
            let y = usize::try_from(y).unwrap_or(0).min(height - 1);
            *at = picture.line(channel + self.channels - 1, y)?.get(..wide)?;
        }
        let rows = rows.get(..weights.len())?;
        simd::down(level, rows, weights, 8, down.get_mut(..wide)?);
        Some(wide)
    }

    /// Scales `source`, samples of `depth` bits, into the rows of `band`: a pair of channels in
    /// turns, or if `apart` each in its own.
    pub(crate) fn scale(
        &self,
        source: (Source<'_>, u8),
        ((from, [out, second]), apart): (Band<'_>, bool),
        scratch: &mut Scratch,
        level: Level,
    ) {
        let wide = self.columns.len();
        let within = if apart { 1 } else { self.channels };
        let high = out.len() / (wide * within).max(1);
        let Scratch {
            held,
            down,
            padded,
            across,
            ..
        } = scratch;
        for (n, y) in (from..).enumerate().take(high) {
            // Whether `down` has both channels in turns.
            let mut both = false;
            for (channel, across) in across.iter_mut().enumerate().take(self.channels) {
                let lent = (!both && source.1 == 8)
                    .then(|| self.down_lent(y, (source.0, channel), down, level));
                if let Some(count) = lent.flatten() {
                    pad(down.get(..count).unwrap_or_default(), None, padded);
                } else {
                    if !both {
                        self.down(y, source, (held, down), level);
                        both = true;
                    }
                    let down = down.get(..self.size[0]).unwrap_or_default();
                    pad(down, (self.channels > 1).then_some(channel), padded);
                }
                let row = if apart || self.channels == 1 {
                    let out = if channel == 0 {
                        &mut *out
                    } else {
                        &mut *second
                    };
                    out.get_mut(n * wide..(n + 1) * wide)
                } else {
                    across.get_mut(..wide)
                };
                let row = row.unwrap_or_default();
                simd::across(level, padded, &self.columns, self.bias, row);
            }
            if apart || self.channels == 1 {
                continue;
            }
            let row = out.get_mut(2 * n * wide..2 * (n + 1) * wide);
            let (row, _) = row.unwrap_or_default().as_chunks_mut::<2>();
            let [cb, cr] = across;
            for ((at, &cb), &cr) in row.iter_mut().zip(cb.iter()).zip(cr.iter()) {
                *at = [cb, cr];
            }
        }
    }

    /// Scales `source`, samples of `depth` bits, into the rows of `band`, two bytes a sample as
    /// P010 has them.
    pub(crate) fn scale_deep(
        &self,
        source: (Source<'_>, u8),
        (from, [out, _]): Band<'_>,
        scratch: &mut Scratch,
        level: Level,
    ) {
        let wide = self.columns.len();
        let mut deep = std::mem::take(&mut scratch.deep);
        deep.iter_mut().for_each(|row| row.resize(wide, 0));
        let lines = out.chunks_exact_mut((2 * wide * self.channels).max(1));
        for (y, line) in (from..).zip(lines) {
            self.row(y, source, &mut deep, (scratch, level));
            let [one, two] = &deep;
            if self.channels == 1 {
                let (line, _) = line.as_chunks_mut::<2>();
                for (at, &s) in line.iter_mut().zip(one) {
                    *at = plain::ten(s, self.bias);
                }
            } else {
                let (line, _) = line.as_chunks_mut::<4>();
                for ((at, &cb), &cr) in line.iter_mut().zip(one).zip(two) {
                    let [[a, b], [c, d]] = [cb, cr].map(|s| plain::ten(s, self.bias));
                    *at = [a, b, c, d];
                }
            }
        }
        scratch.deep = deep;
    }

    /// Output row `y` of `source`, samples of `depth` bits, with 14 bits a sample, 64 to a step of
    /// 8 bits: a channel in each of `out`.
    pub(crate) fn row(
        &self,
        y: usize,
        source: (Source<'_>, u8),
        out: &mut [Vec<i16>],
        (scratch, level): (&mut Scratch, Level),
    ) {
        let count = self.columns.len();
        let Scratch {
            held, down, padded, ..
        } = scratch;
        let down = self.down(y, source, (held, down), level);
        for (channel, out) in out.iter_mut().enumerate().take(self.channels) {
            pad(down, (self.channels > 1).then_some(channel), padded);
            let out = out.get_mut(..count).unwrap_or_default();
            simd::across_deep(level, padded, &self.columns, out);
        }
    }
}

/// Puts a row's samples, or those of one `channel` of two in turn, in `out` from [`PAD`] on, with
/// [`PAD`] of the edge's on both sides.
fn pad(row: &[i16], channel: Option<usize>, out: &mut [i16]) {
    let (pairs, _) = row.as_chunks::<2>();
    let count = channel.map_or(row.len(), |_| pairs.len());
    let Some((left, rest)) = out.split_at_mut_checked(PAD) else {
        return;
    };
    let Some((within, right)) = rest.split_at_mut_checked(count) else {
        return;
    };
    match channel {
        None => within.copy_from_slice(row),
        Some(0) => within
            .iter_mut()
            .zip(pairs)
            .for_each(|(at, [s, _])| *at = *s),
        Some(_) => within
            .iter_mut()
            .zip(pairs)
            .for_each(|(at, [_, s])| *at = *s),
    }
    left.fill(within.first().copied().unwrap_or(0));
    let last = within.last().copied().unwrap_or(0);
    right.iter_mut().take(PAD).for_each(|at| *at = last);
}
