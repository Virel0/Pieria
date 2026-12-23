//! The crafted streams' pictures: slice segments of coding tree units whose syntax elements
//! are chosen at random (ITU-T H.265, 7.3.8), with the contexts kept as a decoder keeps them
//! across tiles, wavefront rows and dependent slice segments (9.3.1).

use pieria_core::Limits;
use pieria_headers::hevc::{SliceType, parse_picture, parse_sequence};

use super::headers::{Segment, parameter_sets, slice_segment};
use super::{Config, Encoder, Random, Writer};
use crate::cabac::{Contexts, ctx, initial};
use crate::layout::Layout;

/// No slice of the picture holds this coding tree block yet.
const NONE: u32 = u32::MAX;

/// A picture being written.
struct Picture<'a> {
    c: &'a Config,
    r: &'a mut Random,
    lay: Layout,
    enc: Encoder,
    /// `CtDepth` of each 8x8 block, and the slice of each coding tree block.
    depth: Vec<u8>,
    slice: Vec<u32>,
    slice_index: u32,
    /// The header of the slice being written.
    header: Segment,
    /// `IsCuQpDeltaCoded`.
    delta_coded: bool,
    /// Whether the slice being written began at a tile's first block and at a row's, and
    /// whether it has gone on into another tile: H.265 lets a slice or a slice segment leave
    /// its tile only if it holds whole tiles, and with wavefronts leave its row only if it
    /// began at the row's start (7.4.7.1).
    slice_from_tile: bool,
    slice_from_row: bool,
    slice_crossed: bool,
}

/// The NAL units of one picture of `c`'s stream.
pub(super) fn picture(c: &Config, r: &mut Random) -> Vec<Vec<u8>> {
    let sets = parameter_sets(c);
    let limits = Limits::default();
    let sps = parse_sequence(&sets[1], &limits).expect("the crafted sequence parameter set");
    let pps = parse_picture(&sets[2], &sps).expect("the crafted picture parameter set");
    let lay = Layout::new(&sps, &pps, &limits).expect("the layout");
    let ctbs = lay.ctbs();
    let mut p = Picture {
        c,
        r,
        enc: Encoder::new(Writer::default(), [0; crate::cabac::CONTEXTS]),
        depth: vec![0; (lay.width / 8) * (lay.height / 8)],
        slice: vec![NONE; ctbs],
        slice_index: 0,
        header: Segment::default(),
        delta_coded: false,
        slice_from_tile: true,
        slice_from_row: true,
        slice_crossed: false,
        lay,
    };
    let mut units = Vec::new();
    let mut ended: Option<Contexts> = None;
    let mut saved: Option<Contexts> = None;
    let mut ts = 0;
    while ts < ctbs {
        ts = p.segment(ts, &mut ended, &mut saved, &mut units);
    }
    units
}

impl Picture<'_> {
    /// Writes one slice segment from the coding tree block `ts` in tile scan; gives the block
    /// the next one starts at.
    fn segment(
        &mut self,
        mut ts: usize,
        ended: &mut Option<Contexts>,
        saved: &mut Option<Contexts>,
        units: &mut Vec<Vec<u8>>,
    ) -> usize {
        let c = self.c;
        let first = self.lay.ts_to_rs[ts] as usize;
        let (from_tile, from_row) = (self.lay.starts_tile[first], self.lay.starts_row[first]);
        let mut dependent = c.dependent && ts != 0 && self.r.one_in(2);
        if from_tile {
            // A slice that began inside a tile ends with it.
            dependent &= self.slice_from_tile;
        } else if self.slice_crossed {
            dependent = true;
        }
        if c.wavefront && from_row && !self.slice_from_row {
            dependent = false;
        }
        if dependent {
            self.slice_crossed |= from_tile;
        } else {
            (
                self.slice_from_tile,
                self.slice_from_row,
                self.slice_crossed,
            ) = (from_tile, from_row, false);
            self.slice_index = units.len() as u32;
            let filtered = (c.vary_filters && self.r.one_in(2)).then(|| {
                let offsets = [self.r.below(5) as i64 - 2, self.r.below(5) as i64 - 2];
                (self.r.one_in(4), offsets)
            });
            self.header = Segment {
                sao: [c.sao && !self.r.one_in(4), c.sao && !self.r.one_in(4)],
                qp_delta: self.r.below(9) as i64 - 4,
                deblocking: filtered,
                across_slices: !c.vary_filters || self.r.one_in(2),
                ..Segment::default()
            };
        }
        self.header.address = first;
        self.header.dependent = dependent;
        let qp = 30 + self.header.qp_delta as i32;
        let fresh = initial(SliceType::I, false, qp);
        self.enc = Encoder::new(Writer::default(), fresh);
        if !self.lay.starts_tile[first] {
            if c.wavefront && self.lay.starts_row[first] {
                self.enc.contexts = self.row_contexts(first, fresh, saved);
            } else if dependent {
                self.enc.contexts = ended.expect("a segment before a dependent one");
            }
        }
        let mut entries = Vec::new();
        let mut crossed = false;
        loop {
            let rs = self.lay.ts_to_rs[ts] as usize;
            self.slice[rs] = self.slice_index;
            let wide = self.lay.ctbs_wide;
            self.coding_tree_unit(rs % wide, rs / wide, rs);
            ts += 1;
            let last = ts == self.lay.ctbs();
            let next = (!last).then(|| self.lay.ts_to_rs[ts] as usize);
            let next_tile = next.is_some_and(|n| self.lay.starts_tile[n]);
            let next_row = next.is_some_and(|n| self.lay.starts_row[n]);
            let mut end = self.r.one_in(c.segment_every);
            // A segment that has left its tile ends with a tile; one that began inside a tile
            // or belongs to a slice that did ends with that tile; and with wavefronts one that
            // began inside a row ends with that row.
            end &= !crossed || next_tile;
            end |= next_tile && !(from_tile && self.slice_from_tile);
            end |= c.wavefront && next_row && !from_row;
            end |= last;
            crossed |= next_tile;
            self.enc.terminate(end);
            let second =
                rs % wide == 1 || (rs > 1 && self.lay.tile_of(rs) != self.lay.tile_of(rs - 2));
            if c.wavefront && second {
                *saved = Some(self.enc.contexts);
            }
            if end {
                *ended = Some(self.enc.contexts);
                break;
            }
            let next = self.lay.ts_to_rs[ts] as usize;
            let tile = next_tile;
            self.slice_crossed |= tile;
            if tile || (c.wavefront && next_row) {
                self.enc.terminate(true);
                entries.push(self.enc.out.bytes.len());
                self.enc.restart();
                self.enc.contexts = if tile {
                    fresh
                } else {
                    self.row_contexts(next, fresh, saved)
                };
            }
        }
        units.push(slice_segment(
            c,
            &self.header,
            &self.enc.out.bytes,
            &entries,
        ));
        ts
    }

    /// The contexts a wavefront row starts with at block `rs` (9.3.2.1).
    fn row_contexts(&self, rs: usize, fresh: Contexts, saved: &Option<Contexts>) -> Contexts {
        let wide = self.lay.ctbs_wide;
        let available = rs >= wide
            && rs % wide + 1 < wide
            && self.slice[rs - wide + 1] == self.slice_index
            && self.lay.tile_of(rs - wide + 1) == self.lay.tile_of(rs);
        saved.filter(|_| available).unwrap_or(fresh)
    }

    /// Whether the coding tree block `other` is in the slice and tile of `rs`.
    fn same(&self, rs: usize, other: usize) -> bool {
        self.slice[other] == self.slice_index && self.lay.tile_of(other) == self.lay.tile_of(rs)
    }

    fn coding_tree_unit(&mut self, x: usize, y: usize, rs: usize) {
        if self.header.sao != [false; 2] {
            self.sao(x, y, rs);
        }
        let log2 = self.c.ctb_log2;
        self.coding_quadtree(x << log2, y << log2, log2, 0);
    }

    /// `sao( )` (7.3.8.3).
    fn sao(&mut self, x: usize, y: usize, rs: usize) {
        let wide = self.lay.ctbs_wide;
        for (allowed, other) in [(x > 0, rs.wrapping_sub(1)), (y > 0, rs.wrapping_sub(wide))] {
            if allowed && self.same(rs, other) {
                let merge = self.r.one_in(3);
                self.enc.decision(ctx::SAO_MERGE, merge);
                if merge {
                    return;
                }
            }
        }
        let most = (1u64 << (self.c.bit_depth.min(10) - 5)) - 1;
        let mut kind = 0;
        for c in 0..3 {
            if !self.header.sao[usize::from(c > 0)] {
                continue;
            }
            if c < 2 {
                kind = self.r.below(3);
                self.enc.decision(ctx::SAO_TYPE, kind != 0);
                if kind != 0 {
                    self.enc.bypass(kind == 2);
                }
            }
            if kind == 0 {
                continue;
            }
            let offsets: Vec<u64> = (0..4).map(|_| self.r.below(most + 1)).collect();
            for &o in &offsets {
                for i in 0..most {
                    self.enc.bypass(i < o);
                    if i >= o {
                        break;
                    }
                }
            }
            if kind == 1 {
                for &o in &offsets {
                    if o != 0 {
                        let sign = self.r.one_in(2);
                        self.enc.bypass(sign);
                    }
                }
                let band = self.r.below(32);
                self.enc.bypass_bits(band, 5);
            } else if c < 2 {
                let class = self.r.below(4);
                self.enc.bypass_bits(class, 2);
            }
        }
    }

    /// Whether the 8x8 block at luma sample (`xn`, `yn`) is split deeper than `depth` and
    /// available to the block at (`x`, `y`).
    fn deeper(&self, x: usize, y: usize, xn: isize, yn: isize, depth: u8) -> bool {
        if xn < 0 || yn < 0 {
            return false;
        }
        let (xn, yn) = (xn as usize, yn as usize);
        let (here, there) = (self.lay.ctb_at(x, y), self.lay.ctb_at(xn, yn));
        self.same(here, there) && self.depth[(yn / 8) * (self.lay.width / 8) + xn / 8] > depth
    }

    /// `coding_quadtree( )` (7.3.8.4).
    fn coding_quadtree(&mut self, x: usize, y: usize, log2: u32, depth: u8) {
        let size = 1usize << log2;
        let (wide, high) = (self.lay.width, self.lay.height);
        let split = if x + size <= wide && y + size <= high && log2 > 3 {
            let split = self.r.below(u64::from(log2)) > 1;
            let (xi, yi) = (x as isize, y as isize);
            let inc = usize::from(self.deeper(x, y, xi - 1, yi, depth))
                + usize::from(self.deeper(x, y, xi, yi - 1, depth));
            self.enc.decision(ctx::SPLIT_CU + inc, split);
            split
        } else {
            log2 > 3
        };
        if let Some(d) = self.c.qp_delta_depth
            && log2 >= self.c.ctb_log2 - d
        {
            self.delta_coded = false;
        }
        if !split {
            return self.coding_unit(x, y, log2, depth);
        }
        let half = size / 2;
        for (dx, dy) in [(0, 0), (half, 0), (0, half), (half, half)] {
            if x + dx < wide && y + dy < high {
                self.coding_quadtree(x + dx, y + dy, log2 - 1, depth + 1);
            }
        }
    }

    /// `coding_unit( )` (7.3.8.5) of an I slice: PCM samples, or intra prediction modes and a
    /// transform tree.
    fn coding_unit(&mut self, x: usize, y: usize, log2: u32, depth: u8) {
        let size = 1usize << log2;
        let across = self.lay.width / 8;
        for by in y / 8..(y + size) / 8 {
            self.depth[by * across + x / 8..][..size / 8].fill(depth);
        }
        let quarters = log2 == 3 && self.r.one_in(3);
        if log2 == 3 {
            self.enc.decision(ctx::PART_MODE, !quarters);
        }
        let c = self.c;
        if c.pcm_every != 0 && !quarters && log2 <= c.ctb_log2.min(5) {
            let pcm = self.r.one_in(c.pcm_every);
            self.enc.terminate(pcm);
            if pcm {
                for (count, bits) in [
                    (size * size, c.bit_depth - 2),
                    (size * size / 2, c.bit_depth - 3),
                ] {
                    for _ in 0..count {
                        let sample = self.r.below(1 << bits);
                        self.enc.out.put(sample, bits);
                    }
                }
                self.enc.restart();
                return;
            }
        }
        let blocks = if quarters { 4 } else { 1 };
        let flags: Vec<bool> = (0..blocks).map(|_| self.r.one_in(2)).collect();
        for &f in &flags {
            self.enc.decision(ctx::PREV_INTRA, f);
        }
        for &f in &flags {
            if f {
                // mpm_idx: 0, 10 or 11.
                let idx = self.r.below(3);
                self.enc.bypass(idx > 0);
                if idx > 0 {
                    self.enc.bypass(idx > 1);
                }
            } else {
                let rem = self.r.below(32);
                self.enc.bypass_bits(rem, 5);
            }
        }
        let chroma = self.r.below(5);
        self.enc.decision(ctx::INTRA_CHROMA, chroma != 4);
        if chroma != 4 {
            self.enc.bypass_bits(chroma, 2);
        }
        self.transform_tree(log2, 0, [true; 2], quarters, 0);
    }

    /// `transform_tree( )` (7.3.8.8), split only where sizes force it, so no
    /// `split_transform_flag` is sent.
    fn transform_tree(
        &mut self,
        log2: u32,
        depth: usize,
        mut chroma: [bool; 2],
        quarters: bool,
        index: usize,
    ) {
        if log2 > 2 {
            for cbf in &mut chroma {
                if *cbf {
                    *cbf = self.r.one_in(2);
                    self.enc.decision(ctx::CBF_CHROMA + depth, *cbf);
                }
            }
        }
        if log2 > self.c.ctb_log2.min(5) || (quarters && depth == 0) {
            for i in 0..4 {
                self.transform_tree(log2 - 1, depth + 1, chroma, quarters, i);
            }
            return;
        }
        let luma = self.r.one_in(2);
        self.enc
            .decision(ctx::CBF_LUMA + usize::from(depth == 0), luma);
        if (luma || chroma != [false; 2]) && self.c.qp_delta_depth.is_some() && !self.delta_coded {
            self.delta_coded = true;
            self.delta_qp();
        }
        if luma {
            self.one_coefficient(log2, 0);
        }
        let chroma_log2 = match (log2, index) {
            (2, 3) => 2,
            (2, _) => return,
            _ => log2 - 1,
        };
        for (c, cbf) in [(1, chroma[0]), (2, chroma[1])] {
            if cbf {
                self.one_coefficient(chroma_log2, c);
            }
        }
    }

    /// `delta_qp( )` (7.3.8.14) with a difference of up to 7 either way.
    fn delta_qp(&mut self) {
        let abs = self.r.below(8);
        for i in 0..abs.min(5) {
            self.enc
                .decision(ctx::CU_QP_DELTA + usize::from(i > 0), true);
        }
        if abs < 5 {
            self.enc
                .decision(ctx::CU_QP_DELTA + usize::from(abs > 0), false);
        } else {
            // The rest as order-0 Exp-Golomb: 0 is "0", 1 and 2 are "10" and a bit.
            let rest = abs - 5;
            self.enc.bypass(rest > 0);
            if rest > 0 {
                self.enc.bypass(false);
                self.enc.bypass(rest == 2);
            }
        }
        if abs != 0 {
            let sign = self.r.one_in(2);
            self.enc.bypass(sign);
        }
    }

    /// `residual_coding( )` (7.3.8.11) for a block whose only coefficient is its first, with
    /// a level of 1 to 6 either way.
    fn one_coefficient(&mut self, log2: u32, c: usize) {
        let offset = if c == 0 {
            3 * (log2 - 2) + ((log2 - 1) >> 2)
        } else {
            15
        } as usize;
        self.enc.decision(ctx::LAST_X + offset, false);
        self.enc.decision(ctx::LAST_Y + offset, false);
        let chroma = usize::from(c > 0);
        let level = 1 + self.r.below(6);
        self.enc
            .decision(ctx::GREATER1 + 1 + 16 * chroma, level > 1);
        if level > 1 {
            self.enc.decision(ctx::GREATER2 + 4 * chroma, level > 2);
        }
        let sign = self.r.one_in(2);
        self.enc.bypass(sign);
        if level > 2 {
            // coeff_abs_level_remaining with a Rice parameter of 0: a unary count.
            for _ in 0..level - 3 {
                self.enc.bypass(true);
            }
            self.enc.bypass(false);
        }
    }
}
