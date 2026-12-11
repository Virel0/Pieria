//! The picture shader's two passes over a picture: `across.comp` filters the source's rows
//! across into an intermediate buffer, `picture.comp` filters that down and converts colours.
//! The intermediate holds a band of source rows at a time: [`Settings::passes`] splits the
//! output's rows so each band's rows fit in [`MID_TARGET`] bytes (or fewer, where
//! `Limits::max_allocation` is smaller), and says which source rows each band reads.
//!
//! The positions here are `picture.comp`'s, worked out in 64-bit floats; the shader works in
//! 32-bit floats, so each band takes [`MARGIN`] more rows at each end than the maths says,
//! within the picture, and the shader clamps every row it reads to the band.

use super::{Colour, Filter, Settings};

/// The most bytes the intermediate buffer is meant to take: past this, a picture is done in
/// bands. Every Vulkan device can bind a storage buffer of at least four times this
/// (`maxStorageBufferRange` is at least 2^27).
pub(crate) const MID_TARGET: u64 = 32 << 20;

/// The most bytes the intermediate buffer may take, whatever the picture: every device's
/// `maxStorageBufferRange` allows it.
pub(crate) const MID_LIMIT: u64 = 1 << 27;

/// Rows more than the maths says each band reads at each end.
const MARGIN: i64 = 2;

/// Invocations per workgroup across in `across.comp`, each taking one output chroma column.
pub(crate) const ACROSS_GROUP: u32 = 64;

/// Source rows each invocation of `across.comp` filters.
pub(crate) const ACROSS_ROWS: u32 = 4;

/// One band of the picture's work: the source rows `across.comp` filters and the output rows
/// `picture.comp` writes from them, each as the first and how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Band {
    /// Source luma rows.
    pub(crate) luma_rows: [u32; 2],
    /// Source chroma rows.
    pub(crate) chroma_rows: [u32; 2],
    /// Output chroma rows (each with the two luma rows beside it).
    pub(crate) blocks: [u32; 2],
}

/// The bands and the intermediate buffer they share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Passes {
    /// The bands, top to bottom.
    pub(crate) bands: Vec<Band>,
    /// Where each region of the intermediate starts, in floats: luma at the output's luma
    /// columns, chroma at its luma columns, chroma at its chroma columns, luma at its chroma
    /// columns (the second and fourth only when colours change).
    pub(crate) regions: [u32; 4],
    /// The intermediate buffer's bytes.
    pub(crate) mid_bytes: u64,
}

/// Rows from `first` to `last` (inclusive, maybe outside the picture) widened by [`MARGIN`] and
/// kept within `count` rows, as the first and how many.
fn rows(first: i64, last: i64, count: u32) -> [u32; 2] {
    let end = i64::from(count) - 1;
    let first = (first - MARGIN).clamp(0, end);
    let last = (last + MARGIN).clamp(first, end);
    let n = last - first + 1;
    [first, n].map(|v| u32::try_from(v).unwrap_or(0))
}

/// The source rows (first and last, maybe outside the picture) a filter at position p,
/// stretched s times, reads: every row strictly within its reach.
fn reach(filter: Filter, p: f64, s: f64) -> [i64; 2] {
    let radius = s * match filter {
        Filter::Bilinear => 1.0,
        Filter::Bicubic => 2.0,
    };
    let first = (p - radius).floor() as i64 + 1;
    let last = ((p + radius).ceil() as i64 - 1).max(first);
    [first, last]
}

impl Settings {
    /// The band covering output chroma rows `blocks` (first, how many).
    fn band(&self, blocks: [u32; 2]) -> Band {
        let [src_h, dst_h] = [self.input.size[1], self.output.size[1]].map(f64::from);
        let ratio = src_h / dst_h;
        let stretch = ratio.max(1.0);
        let [in_y, out_y] =
            [self.input.siting, self.output.siting].map(|s| f64::from(s.offset()[1]));
        let colour = !matches!(self.colour, Colour::Keep);
        let f = self.filter;
        let [b0, b1] = [blocks[0], blocks[0] + blocks[1] - 1].map(f64::from);
        let last_luma = (2.0 * b1 + 1.0).min(dst_h - 1.0);
        let luma_at = |y: f64| (y + 0.5) * ratio - 0.5;
        let chroma_at = |b: f64| (2.0 * b + out_y + 0.5) * ratio - 0.5;
        // Luma rows: luma at the luma rows, and at the chroma rows when colours change.
        let mut luma = [
            reach(f, luma_at(2.0 * b0), stretch)[0],
            reach(f, luma_at(last_luma), stretch)[1],
        ];
        // Chroma rows: chroma at the chroma rows, and at the luma rows when colours change.
        let mut chroma = [
            reach(f, (chroma_at(b0) - in_y) / 2.0, stretch)[0],
            reach(f, (chroma_at(b1) - in_y) / 2.0, stretch)[1],
        ];
        if colour {
            let s = (ratio * 2.0).max(1.0);
            luma[0] = luma[0].min(reach(f, chroma_at(b0), s)[0]);
            luma[1] = luma[1].max(reach(f, chroma_at(b1), s)[1]);
            let s = (ratio * 0.5).max(1.0);
            chroma[0] = chroma[0].min(reach(f, (luma_at(2.0 * b0) - in_y) / 2.0, s)[0]);
            chroma[1] = chroma[1].max(reach(f, (luma_at(last_luma) - in_y) / 2.0, s)[1]);
        }
        let [_, chroma_h] = self.input.chroma_size();
        Band {
            luma_rows: rows(luma[0], luma[1], self.input.size[1]),
            chroma_rows: rows(chroma[0], chroma[1], chroma_h),
            blocks,
        }
    }

    /// Floats a row of each region takes: luma and chroma at luma columns, chroma and luma at
    /// chroma columns. Rows hold a whole number of pairs of output chroma columns, as
    /// `picture.comp` reads two at a time.
    fn strides(&self) -> [u64; 4] {
        let pairs = u64::from(self.output.size[0].div_ceil(4));
        let colour = u64::from(!matches!(self.colour, Colour::Keep));
        [4 * pairs, 8 * pairs * colour, 4 * pairs, 2 * pairs * colour]
    }

    /// The regions and bytes of an intermediate holding `bands`' rows.
    fn mid(&self, bands: &[Band]) -> ([u32; 4], u64) {
        let most = |rows: fn(&Band) -> u32| bands.iter().map(rows).max().map_or(0, u64::from);
        let luma = most(|b| b.luma_rows[1]);
        let chroma = most(|b| b.chroma_rows[1]);
        let [lh, cl, cc, lc] = self.strides();
        let sizes = [luma * lh, chroma * cl, chroma * cc, luma * lc];
        let mut regions = [0u32; 4];
        let mut at = 0u64;
        for (region, size) in regions.iter_mut().zip(sizes) {
            *region = u32::try_from(at).unwrap_or(u32::MAX);
            // Each region starts on a multiple of four floats, for picture.comp's vec4 reads.
            at += size.next_multiple_of(4);
        }
        (regions, (at * 4).max(16))
    }

    /// Splits the output's chroma rows into as few bands as keep the intermediate within
    /// `target` bytes (or as near as one output row each allows), halving them until it does.
    pub(crate) fn passes(&self, target: u64) -> Passes {
        let [_, chroma_rows] = self.output.chroma_size();
        let mut count = 1u32;
        loop {
            let per = chroma_rows.div_ceil(count);
            let bands: Vec<Band> = (0..chroma_rows)
                .step_by(usize::try_from(per).unwrap_or(1).max(1))
                .map(|first| self.band([first, per.min(chroma_rows - first)]))
                .collect();
            let (regions, mid_bytes) = self.mid(&bands);
            if mid_bytes <= target || per == 1 {
                return Passes {
                    bands,
                    regions,
                    mid_bytes,
                };
            }
            count = count.saturating_mul(2).min(chroma_rows);
        }
    }
}

#[cfg(test)]
mod tests;
