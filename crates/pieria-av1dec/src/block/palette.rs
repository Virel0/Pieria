//! Palettes: the colours of a block's palettes (5.11.46) with the cache they may come from,
//! and the map of which colour each sample takes (5.11.49 and 5.11.50).

use pieria_av1_tables::{PALETTE_COLOR_CONTEXT, PALETTE_COLOR_HASH_MULTIPLIERS};

use super::Block;
use crate::cdf::{self, Table};
use crate::consts::{block_height, block_width, mi_height_log2, mi_width_log2, mode};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, ceil_log2, clip1, put};

/// `PALETTE_COLORS` and `PALETTE_NUM_NEIGHBORS`.
const COLORS: usize = 8;
const NEIGHBORS: usize = 3;
/// The samples a row of a colour map holds.
pub(crate) const MAP_STRIDE: usize = 64;

/// The CDF arrays of `palette_color_idx_y` and `palette_color_idx_uv` by palette size less 2.
const Y_COLOR: [Table; 7] = [
    cdf::PALETTE_SIZE_2_Y_COLOR,
    cdf::PALETTE_SIZE_3_Y_COLOR,
    cdf::PALETTE_SIZE_4_Y_COLOR,
    cdf::PALETTE_SIZE_5_Y_COLOR,
    cdf::PALETTE_SIZE_6_Y_COLOR,
    cdf::PALETTE_SIZE_7_Y_COLOR,
    cdf::PALETTE_SIZE_8_Y_COLOR,
];
const UV_COLOR: [Table; 7] = [
    cdf::PALETTE_SIZE_2_UV_COLOR,
    cdf::PALETTE_SIZE_3_UV_COLOR,
    cdf::PALETTE_SIZE_4_UV_COLOR,
    cdf::PALETTE_SIZE_5_UV_COLOR,
    cdf::PALETTE_SIZE_6_UV_COLOR,
    cdf::PALETTE_SIZE_7_UV_COLOR,
    cdf::PALETTE_SIZE_8_UV_COLOR,
];

/// `get_palette_color_context( colorMap, r, c, n )`: `ColorOrder` and the context its
/// `ColorContextHash` gives.
fn color_context(map: &[u8], r: usize, c: usize, n: usize) -> ([u8; COLORS], usize) {
    let mut scores = [0u32; COLORS];
    let mut order = [0u8, 1, 2, 3, 4, 5, 6, 7];
    let mut add = |row: usize, col: usize, score: u32| {
        let neighbor = usize::from(at(map, row * MAP_STRIDE + col));
        if let Some(s) = scores.get_mut(neighbor) {
            *s += score;
        }
    };
    if c > 0 {
        add(r, c - 1, 2);
    }
    if r > 0 && c > 0 {
        add(r - 1, c - 1, 1);
    }
    if r > 0 {
        add(r - 1, c, 2);
    }
    for i in 0..NEIGHBORS {
        let mut max_score = at(&scores, i);
        let mut max_idx = i;
        for j in i + 1..n.min(COLORS) {
            if at(&scores, j) > max_score {
                max_score = at(&scores, j);
                max_idx = j;
            }
        }
        if max_idx != i {
            let max_order = at(&order, max_idx);
            scores.copy_within(i..max_idx, i + 1);
            order.copy_within(i..max_idx, i + 1);
            put(&mut scores, i, max_score);
            put(&mut order, i, max_order);
        }
    }
    let hash: u32 = scores
        .iter()
        .zip(PALETTE_COLOR_HASH_MULTIPLIERS)
        .map(|(&s, m)| s * u32::from(m))
        .sum();
    let ctx = at(&PALETTE_COLOR_CONTEXT, hash as usize).max(0) as usize;
    (order, ctx)
}

/// Merges a block's colours taken from the cache with those read after, both ascending
/// (`sort( )` of 5.11.46).
fn sort(colors: &mut [u16]) {
    colors.sort_unstable();
}

impl<S: Symbols> Tile<'_, S> {
    /// `get_palette_cache( plane )`: the colours of the blocks above and left, merged.
    fn palette_cache(&self, b: &Block, plane: usize) -> ([u16; 2 * COLORS], usize) {
        let which = plane.min(1);
        let above_n = if !(b.row * 4).is_multiple_of(64) {
            usize::from(at(&self.mi(b.row - 1, b.col).palette_size, which))
        } else {
            0
        };
        let left_n = if b.avail_l {
            usize::from(at(&self.mi(b.row, b.col - 1).palette_size, which))
        } else {
            0
        };
        let line = |l: &[Vec<[u16; 8]>; 2], i: usize| at(l.get(which).map_or(&[][..], |v| v), i);
        let above = line(&self.ctx.above_palette, b.col);
        let left = line(&self.ctx.left_palette, b.row);
        let mut cache = [0u16; 2 * COLORS];
        let mut n = 0;
        let mut push = |cache: &mut [u16; 2 * COLORS], value: u16| {
            if n == 0 || at(&cache[..], n - 1) != value {
                put(cache, n, value);
                n += 1;
            }
        };
        let (mut a, mut l) = (0, 0);
        while a < above_n && l < left_n {
            let (above_c, left_c) = (at(&above, a), at(&left, l));
            if left_c < above_c {
                push(&mut cache, left_c);
                l += 1;
            } else {
                push(&mut cache, above_c);
                a += 1;
                if left_c == above_c {
                    l += 1;
                }
            }
        }
        for &value in above.get(a..above_n).unwrap_or_default() {
            push(&mut cache, value);
        }
        for &value in left.get(l..left_n).unwrap_or_default() {
            push(&mut cache, value);
        }
        (cache, n)
    }

    /// The colours of plane `plane` (luma or U) that come from the cache or are read as
    /// deltas: everything of `palette_mode_info` between the size and the sort.
    fn read_colors(&mut self, b: &mut Block, plane: usize, size: usize) {
        let depth = self.f.bit_depth;
        let (cache, cache_n) = self.palette_cache(b, plane);
        let mut colors = [0u16; COLORS];
        let mut n = 0;
        for &cached in cache.iter().take(cache_n) {
            if n >= size {
                break;
            }
            if self.sym.literal(1) == 1 {
                put(&mut colors, n, cached);
                n += 1;
                self.to.tools.hit(Tool::PaletteCache);
            }
        }
        if n < size {
            put(&mut colors, n, self.sym.literal(depth) as u16);
            n += 1;
        }
        let mut bits = 0;
        if n < size {
            bits = depth - 3 + self.sym.literal(2);
        }
        while n < size {
            // Luma's colours differ by at least one; chroma's may repeat.
            let delta = self.sym.literal(bits) as i32 + i32::from(plane == 0);
            let color = clip1(i32::from(at(&colors, n - 1)) + delta, depth);
            put(&mut colors, n, color);
            let range = (1i32 << depth) - i32::from(color) - i32::from(plane == 0);
            bits = bits.min(ceil_log2(range.max(0) as u32));
            n += 1;
        }
        sort(colors.get_mut(..size).unwrap_or_default());
        put(&mut b.palette, plane, colors);
    }

    /// The V colours of a chroma palette of `size`.
    fn read_colors_v(&mut self, b: &mut Block, size: usize) {
        let depth = self.f.bit_depth;
        let mut colors = [0u16; COLORS];
        if self.sym.literal(1) == 1 {
            let bits = depth - 4 + self.sym.literal(2);
            let max = 1i32 << depth;
            let mut value = self.sym.literal(depth) as i32;
            put(&mut colors, 0, value as u16);
            for slot in colors.iter_mut().take(size).skip(1) {
                let mut delta = self.sym.literal(bits) as i32;
                if delta != 0 && self.sym.literal(1) == 1 {
                    delta = -delta;
                }
                value += delta;
                if value < 0 {
                    value += max;
                }
                if value >= max {
                    value -= max;
                }
                value = i32::from(clip1(value, depth));
                *slot = value as u16;
            }
        } else {
            for slot in colors.iter_mut().take(size) {
                *slot = self.sym.literal(depth) as u16;
            }
        }
        b.palette[2] = colors;
    }

    /// `palette_mode_info( )`.
    pub(crate) fn palette_mode_info(&mut self, b: &mut Block) {
        let size_ctx = mi_width_log2(b.size) + mi_height_log2(b.size) - 2;
        if b.y_mode == mode::DC {
            let mut ctx = 0;
            if b.avail_u && self.mi(b.row - 1, b.col).palette_size[0] > 0 {
                ctx += 1;
            }
            if b.avail_l && self.mi(b.row, b.col - 1).palette_size[0] > 0 {
                ctx += 1;
            }
            if self.read(cdf::PALETTE_Y_MODE, size_ctx * 3 + ctx) == 1 {
                let size = self.read(cdf::PALETTE_Y_SIZE, size_ctx) + 2;
                b.palette_size[0] = size;
                self.read_colors(b, 0, size);
                self.to.tools.hit(Tool::PaletteY);
            }
        }
        if b.has_chroma && b.uv_mode == mode::DC {
            let ctx = usize::from(b.palette_size[0] > 0);
            if self.read(cdf::PALETTE_UV_MODE, ctx) == 1 {
                let size = self.read(cdf::PALETTE_UV_SIZE, size_ctx) + 2;
                b.palette_size[1] = size;
                self.read_colors(b, 1, size);
                self.read_colors_v(b, size);
                self.to.tools.hit(Tool::PaletteUv);
            }
        }
    }

    /// One plane's colour map: `ColorMapY` or `ColorMapUV`, `block` samples each way of which
    /// `onscreen` lie in the frame.
    fn color_map(&mut self, which: usize, n: usize, block: [usize; 2], onscreen: [usize; 2]) {
        let tables = if which == 0 { &Y_COLOR } else { &UV_COLOR };
        let Some(&table) = tables.get(n.saturating_sub(2)) else {
            return;
        };
        let [block_w, block_h] = block;
        let [on_w, on_h] = [onscreen[0].clamp(1, 64), onscreen[1].clamp(1, 64)];
        let first = self.sym.non_symmetric(n as u32) as u8;
        let Some(map) = self.color_map.get_mut(which) else {
            return;
        };
        put(map, 0, first);
        for i in 1..on_h + on_w - 1 {
            let last = i.saturating_sub(on_h - 1);
            for j in (last..=i.min(on_w - 1)).rev() {
                let Some(map) = self.color_map.get(which) else {
                    return;
                };
                let (order, ctx) = color_context(map, i - j, j, n);
                let index = self.sym.symbol(self.cdf.get(table, ctx));
                if let Some(map) = self.color_map.get_mut(which) {
                    put(map, (i - j) * MAP_STRIDE + j, at(&order, index));
                }
            }
        }
        let Some(map) = self.color_map.get_mut(which) else {
            return;
        };
        for row in map.as_chunks_mut::<MAP_STRIDE>().0.iter_mut().take(on_h) {
            let edge = at(row, on_w - 1);
            if let Some(past) = row.get_mut(on_w..block_w.min(MAP_STRIDE)) {
                past.fill(edge);
            }
        }
        for i in on_h..block_h.min(64) {
            map.copy_within((on_h - 1) * MAP_STRIDE..on_h * MAP_STRIDE, i * MAP_STRIDE);
        }
        self.tape.color_map(map, block_h);
    }

    /// `palette_tokens( )`.
    pub(crate) fn palette_tokens(&mut self, b: &Block) {
        let mut block = [block_width(b.size), block_height(b.size)];
        let mut onscreen = [
            block[0].min((self.f.mi_cols - b.col) * 4),
            block[1].min((self.f.mi_rows - b.row) * 4),
        ];
        if b.palette_size[0] > 0 {
            self.color_map(0, b.palette_size[0], block, onscreen);
        }
        if b.palette_size[1] > 0 {
            let sub = [self.f.sub_x, self.f.sub_y];
            for ((size, on), s) in block.iter_mut().zip(&mut onscreen).zip(sub) {
                *size >>= s;
                *on >>= s;
                if *size < 4 {
                    *size += 2;
                    *on += 2;
                }
            }
            self.color_map(1, b.palette_size[1], block, onscreen);
        }
    }

    /// Keeps the block's palettes for the caches of the blocks right of and below it.
    pub(crate) fn keep_palette(&mut self, b: &Block) {
        for which in 0..2 {
            if at(&b.palette_size, which) == 0 {
                continue;
            }
            let colors = at(&b.palette, which);
            let c = &mut self.ctx;
            let lines = [
                (c.above_palette.get_mut(which), b.col..b.col + b.w4),
                (c.left_palette.get_mut(which), b.row..b.row + b.h4),
            ];
            for (line, range) in lines {
                if let Some(part) = line.and_then(|l| l.get_mut(range)) {
                    part.fill(colors);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
