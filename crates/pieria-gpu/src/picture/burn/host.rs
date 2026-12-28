//! Bitmaps laid over pictures in the host's memory by the processor, as the composite shader does
//! it: every luma sample's colour is what all bitmaps add to it and what of it they let through, and
//! a chroma sample's the mean of its block's.
//!
//! Subtitles stay for seconds and their bitmaps are small beside the picture, so what they add and
//! let through is worked out once, in floats, for the rows and columns they reach ([`Burned::cover`]).
//! Each picture they stay on then takes one product and one sum a sample there, in integers.

use std::ops::Range;

use super::pack::{Visible, all_visible};
use super::{Bitmap, Coding, Target, coded_as, hdr, rows, taken};
use crate::decode::DecodeError;
use crate::picture::{Colour, Layout, Transfer};

/// The bits of a share of a sample, and of what is added to it.
const SHARE: u32 = 14;

/// What bitmaps do to a run of samples: what each adds, half a step more for rounding, and the share
/// of the sample they let through, both with [`SHARE`] bits.
#[derive(Debug, Clone, Default)]
struct Over {
    added: Vec<i32>,
    through: Vec<i16>,
}

/// A row of chroma and its two of luma where bitmaps reach them.
#[derive(Debug, Clone)]
struct Row {
    /// Its number among chroma's.
    y: usize,
    /// The first pair of columns and the one after the last.
    pairs: Range<usize>,
    /// Where its samples start in [`Burned::over`]: twice as many as it has pairs for each of the
    /// two rows of luma, and then for chroma's Cb and Cr in turn.
    at: usize,
}

/// What one pixel of a bitmap adds to luma, Cb and Cr, and its alpha, from 0 to 1.
type Added = [f32; 4];

/// Bitmaps laid over pictures of one layout on the processor.
#[derive(Debug, Clone)]
pub struct Burned {
    output: Layout,
    target: Target,
    rows: [[f32; 4]; 3],
    adjust: [[f64; 4]; 3],
    /// The bitmaps `over` was made of.
    shown: Vec<Bitmap>,
    reached: Vec<Row>,
    over: Over,
}

impl Burned {
    /// For NV12 pictures of `output`, whose colours have gone through `colour`, and bitmaps whose
    /// colours turn into Y'CbCr as `coding` says, or are placed at [`super::REFERENCE_WHITE`] in
    /// `hdr` where the pictures are HDR still.
    pub fn new(
        output: &Layout,
        colour: Colour,
        coding: Coding,
        hdr: Option<Transfer>,
    ) -> Result<Self, DecodeError> {
        let target = Target { coding, hdr };
        taken(colour, target)?;
        if output.bit_depth != 8 {
            return Err(DecodeError::Unsupported(
                "the processor burns subtitles into pictures of 8 bits".to_owned(),
            ));
        }
        Ok(Self::over(output, target))
    }

    /// As [`Burned::new`] for P010 pictures, of 10 bits, whose colours are kept.
    pub fn deep(
        output: &Layout,
        coding: Coding,
        hdr: Option<Transfer>,
    ) -> Result<Self, DecodeError> {
        let target = Target { coding, hdr };
        taken(Colour::Keep, target)?;
        if output.bit_depth != 10 {
            return Err(DecodeError::Internal("P010 pictures of other than 10 bits"));
        }
        Ok(Self::over(output, target))
    }

    fn over(output: &Layout, target: Target) -> Self {
        let rows = rows(output, coded_as(output, target));
        Self {
            output: *output,
            target,
            rows: rows.map(|row| row.map(|k| k as f32)),
            adjust: hdr::adjustment(output, target.coding),
            shown: Vec::new(),
            reached: Vec::new(),
            over: Over::default(),
        }
    }

    /// Lays `bitmaps` over `picture`, each over those before it.
    pub fn burn(&mut self, picture: &mut [u8], bitmaps: Vec<Bitmap>) -> Result<(), DecodeError> {
        let [wide, high] = self.output.size.map(|n| n as usize);
        let [pairs, _] = self.output.chroma_size().map(|n| n as usize);
        if picture.len() as u64 != self.output.frame_bytes() {
            return Err(DecodeError::Internal("a picture of another size"));
        }
        if bitmaps != self.shown {
            self.shown.clear();
            self.cover(&bitmaps)?;
            self.shown = bitmaps;
        }
        let bytes = if self.output.bit_depth > 8 { 2 } else { 1 };
        let (luma, chroma) = picture.split_at_mut(wide * high * bytes);
        for row in &self.reached {
            let Range { start, end } = row.pairs;
            let count = 2 * (end - start);
            let lay = |plane: &mut [u8], from: usize, to: usize, part: usize| {
                let samples = plane.get_mut(from * bytes..to * bytes).unwrap_or_default();
                match bytes {
                    1 => self.over.lay(row.at + part * count, count, samples),
                    _ => self.over.lay_deep(row.at + part * count, count, samples),
                }
            };
            for down in 0..2 {
                let y = 2 * row.y + down;
                if y < high {
                    let from = y * wide;
                    lay(luma, from + 2 * start, from + wide.min(2 * end), down);
                }
            }
            let from = 2 * row.y * pairs;
            lay(chroma, from + 2 * start, from + 2 * end, 2);
        }
        Ok(())
    }

    /// Works out what `bitmaps` do to the samples they reach. It never takes more than nine bytes for
    /// each pixel of the picture, however many they are.
    fn cover(&mut self, bitmaps: &[Bitmap]) -> Result<(), DecodeError> {
        self.reached.clear();
        self.over.added.clear();
        self.over.through.clear();
        let [_, high] = self.output.size;
        let parts = all_visible(bitmaps, self.output.size)?;
        let first = parts.iter().map(|v| v.at[1] / 2).min().unwrap_or(0);
        let last = parts
            .iter()
            .map(|v| (v.at[1] + v.size[1]).div_ceil(2))
            .max();
        let mut held = Held::default();
        for y in first..last.unwrap_or(0) {
            let within = |v: &&Visible| v.at[1] < 2 * y + 2 && v.at[1] + v.size[1] > 2 * y;
            let reach = parts.iter().filter(within);
            let pairs = reach.clone().fold(None, |reached: Option<[u32; 2]>, v| {
                let own = [v.at[0] / 2, (v.at[0] + v.size[0]).div_ceil(2)];
                let [from, to] = reached.unwrap_or(own);
                Some([from.min(own[0]), to.max(own[1])])
            });
            let Some(pairs) = pairs.map(|[from, to]| from as usize..to as usize) else {
                continue;
            };
            held.clear(2 * pairs.len());
            for v in reach {
                let Some(bitmap) = bitmaps.get(v.index) else {
                    continue;
                };
                for (down, line) in held.lines.iter_mut().enumerate() {
                    let row = (2 * y + down as u32).checked_sub(v.at[1]);
                    let Some(row) = row.filter(|&row| row < v.size[1]) else {
                        continue;
                    };
                    let from = (v.skip[1] + row) as usize * bitmap.width as usize;
                    let from = 4 * (from + v.skip[0] as usize);
                    let pixels = bitmap.pixels.get(from..from + 4 * v.size[0] as usize);
                    let onto = line.get_mut(v.at[0] as usize - 2 * pairs.start..);
                    let pixels = pixels.unwrap_or_default().as_chunks::<4>().0;
                    self.lay_line(pixels, bitmap.alpha, onto.unwrap_or_default());
                }
            }
            let Some(kept) = held.covered() else {
                continue;
            };
            let at = self.over.added.len();
            let pairs = pairs.start + kept.start..pairs.start + kept.end;
            let left = [
                self.output.size[0] as usize - 2 * pairs.start,
                (high - 2 * y) as usize,
            ];
            held.put(kept, left, &mut self.over);
            self.reached.push(Row {
                y: y as usize,
                pairs,
                at,
            });
        }
        Ok(())
    }

    /// Lays a row of a bitmap's `pixels`, shown at `alpha`, over what the ones before it did.
    fn lay_line(&self, pixels: &[[u8; 4]], alpha: u8, onto: &mut [Added]) {
        let opacity = f32::from(alpha) / (255.0 * 255.0);
        // Neighbours mostly have the same colour.
        let mut last = ([0; 4], [0.0; 4]);
        for (onto, pixel) in onto.iter_mut().zip(pixels) {
            if pixel[3] == 0 {
                continue;
            }
            if last.0 != *pixel {
                last = (*pixel, self.added(*pixel, opacity));
            }
            let [y, cb, cr, own] = last.1;
            let [to_y, to_cb, to_cr, covered] = *onto;
            let through = 1.0 - own;
            *onto = [
                y + through * to_y,
                cb + through * to_cb,
                cr + through * to_cr,
                own + through * covered,
            ];
        }
    }

    /// What `pixel` adds on its own, its values times `opacity` from 0 to 1.
    fn added(&self, pixel: [u8; 4], opacity: f32) -> Added {
        let [mut r, mut g, mut b, alpha] = pixel.map(|v| f32::from(v) * opacity);
        if let Some(transfer) = self.target.hdr {
            let [red, green, blue, all] = pixel.map(f64::from);
            let [red, green, blue] = [red, green, blue].map(|v| (v / all).min(1.0));
            let sdr = self
                .adjust
                .map(|[r, g, b, black]| r * red + g * green + b * blue + black);
            [r, g, b] = hdr::signal(transfer, sdr).map(|e| e as f32 * alpha);
        }
        let [y, cb, cr] = self
            .rows
            .map(|[by_r, by_g, by_b, zero]| by_r * r + by_g * g + by_b * b + zero * alpha);
        [y, cb, cr, alpha]
    }
}

/// What bitmaps add to two rows of luma's samples, and their alpha, as they're laid.
#[derive(Default)]
struct Held {
    lines: [Vec<Added>; 2],
}

impl Held {
    fn clear(&mut self, count: usize) {
        for line in &mut self.lines {
            line.clear();
            line.resize(count, [0.0; 4]);
        }
    }

    /// From the first pair of columns anything covers to after the last.
    fn covered(&self) -> Option<Range<usize>> {
        let any = |line: &Vec<Added>, end: bool| {
            let covers = |&[.., alpha]: &Added| alpha > 0.0;
            let mut samples = line.iter();
            match end {
                false => samples.position(covers),
                true => samples.rposition(covers),
            }
        };
        let first = self
            .lines
            .iter()
            .filter_map(|line| any(line, false))
            .min()?;
        let last = self.lines.iter().filter_map(|line| any(line, true)).max()?;
        Some(first / 2..last / 2 + 1)
    }

    /// Puts the `pairs` of columns at the end of `over`: luma's two rows, and then chroma's, each
    /// the mean of the samples of its block that are in the picture, which has `wide` columns and
    /// `high` rows left from the first on.
    fn put(&self, pairs: Range<usize>, [wide, high]: [usize; 2], over: &mut Over) {
        let lines = self.lines.each_ref();
        let lines = lines.map(|l| l.get(2 * pairs.start..2 * pairs.end).unwrap_or_default());
        for line in lines {
            line.iter()
                .for_each(|&[y, _, _, alpha]| over.push(y, alpha));
        }
        let [one, two] = lines.map(|line| line.as_chunks::<2>().0);
        for (x, (one, two)) in one.iter().zip(two).enumerate() {
            let mut sum = [0.0; 4];
            let mut count = 0.0;
            for block in [one, two].into_iter().take(high) {
                for own in block.iter().take(wide - 2 * x) {
                    sum.iter_mut().zip(own).for_each(|(sum, own)| *sum += own);
                    count += 1.0;
                }
            }
            let [_, cb, cr, alpha] = sum.map(|sum| sum / count);
            over.push(cb, alpha);
            over.push(cr, alpha);
        }
    }
}

impl Over {
    fn push(&mut self, added: f32, alpha: f32) {
        let one = (1u32 << SHARE) as f32;
        self.added.push(((added + 0.5) * one).round() as i32);
        self.through.push(((1.0 - alpha) * one).round() as i16);
    }

    /// Lays `count` samples from `at` on over `samples`.
    fn lay(&self, at: usize, count: usize, samples: &mut [u8]) {
        let added = self.added.get(at..at + count).unwrap_or_default();
        let through = self.through.get(at..at + count).unwrap_or_default();
        for ((s, added), through) in samples.iter_mut().zip(added).zip(through) {
            let sum = i32::from(*s) * i32::from(*through) + added;
            *s = (sum >> SHARE).clamp(0, 255) as u8;
        }
    }

    /// The same over `samples` of 10 bits, two bytes each as P010 has them.
    fn lay_deep(&self, at: usize, count: usize, samples: &mut [u8]) {
        let added = self.added.get(at..at + count).unwrap_or_default();
        let through = self.through.get(at..at + count).unwrap_or_default();
        let (samples, _) = samples.as_chunks_mut::<2>();
        for ((s, added), through) in samples.iter_mut().zip(added).zip(through) {
            let sum = i32::from(u16::from_le_bytes(*s) >> 6) * i32::from(*through) + added;
            let laid = (sum >> SHARE).clamp(0, 1023) as u16;
            *s = (laid << 6).to_le_bytes();
        }
    }
}

#[cfg(test)]
mod tests;
