//! The motion vector stack of 7.10.2 (`find_mv_stack`) for a block predicted from
//! `LAST_FRAME` alone, as the frames here are coded: no compound prediction, global motion
//! of type `IDENTITY` (so `GlobalMvs[ 0 ]` is zero), no motion field from earlier frames
//! (`use_ref_frame_mvs` 0, which the sequence header's lack of order hints implies), every
//! `RefFrameSignBias` 0 and `force_integer_mv` 0. The stack gives the candidates `NEARESTMV`,
//! `NEARMV` and `NEWMV` start from, and the contexts of `new_mv`, `zero_mv`, `ref_mv` and
//! `drl_mode`.

use crate::frame::{Entry, Grid, Inter, Mv, TileRect, inter_mode};

/// `REF_CAT_LEVEL`: the bonus weight of the candidates next to the block.
const REF_CAT_LEVEL: u32 = 640;
/// `MAX_REF_MV_STACK_SIZE`.
const MAX_STACK: usize = 8;
/// `MV_BORDER`, in eighths of a sample.
const MV_BORDER: i32 = 128;

/// The stack and contexts of one block.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stack {
    /// `RefStackMv[ idx ][ 0 ]`: the first `found` entries, and at least two.
    mvs: [Mv; MAX_STACK],
    weights: [u32; MAX_STACK],
    /// `NumMvFound`.
    pub(crate) found: usize,
    /// `NewMvContext`.
    pub(crate) new_ctx: usize,
    /// `RefMvContext`.
    pub(crate) ref_ctx: usize,
    /// `ZeroMvContext`: 0 without the temporal scan.
    pub(crate) zero_ctx: usize,
    /// `DrlCtxStack`.
    drl: [usize; MAX_STACK],
}

impl Stack {
    /// `RefStackMv[ idx ][ 0 ]`.
    pub(crate) fn mv(&self, idx: usize) -> Mv {
        self.mvs.get(idx).copied().unwrap_or([0, 0])
    }

    /// `DrlCtxStack[ idx ]`.
    pub(crate) fn drl_ctx(&self, idx: usize) -> usize {
        self.drl.get(idx).copied().unwrap_or(0)
    }

    /// `PredMv[ 0 ]` of a block coded with `mode` and `RefMvIdx` `idx` (5.11.26), for the inter
    /// modes but `GLOBALMV`, whose vector is zero.
    pub(crate) fn pred(&self, mode: u8, idx: usize) -> Mv {
        match mode {
            inter_mode::NEARESTMV => self.mv(0),
            inter_mode::GLOBALMV => [0, 0],
            inter_mode::NEWMV if self.found <= 1 => self.mv(0),
            _ => self.mv(idx),
        }
    }
}

impl Stack {
    /// How the vector `mv` is coded with this stack: as the mode that predicts it exactly
    /// where one does (`NEARESTMV`, `GLOBALMV`, `NEARMV` at index 1), else as `NEWMV` from
    /// the first entry; none if the difference can't be coded.
    pub(crate) fn code(&self, mv: Mv, allow_hp: bool) -> Option<Inter> {
        let of = |mode, ref_mv_idx| Inter {
            mode,
            ref_mv_idx,
            mv,
        };
        if mv == self.pred(inter_mode::NEARESTMV, 0) {
            return Some(of(inter_mode::NEARESTMV, 0));
        }
        if mv == [0, 0] {
            return Some(of(inter_mode::GLOBALMV, 0));
        }
        if mv == self.pred(inter_mode::NEARMV, 1) {
            return Some(of(inter_mode::NEARMV, 1));
        }
        let pred = self.pred(inter_mode::NEWMV, 0);
        let codable = |d: i32| crate::mvcode::codable(d, allow_hp);
        (codable(mv[0] - pred[0]) && codable(mv[1] - pred[1])).then(|| of(inter_mode::NEWMV, 0))
    }
}

/// [`find_in`] for a frame of one tile.
#[cfg(test)]
pub(crate) fn find<F: Fn(usize, usize) -> bool>(
    grid: &Grid,
    written: F,
    r: usize,
    c: usize,
    bsl: u32,
    allow_hp: bool,
) -> Stack {
    let (cols, rows) = grid.dims();
    find_in(
        grid,
        written,
        TileRect::whole(cols, rows),
        (r, c, bsl),
        allow_hp,
    )
}

/// The search of 7.10.2 for the square block of `1 << bsl` 4 × 4 blocks at `r`, `c` of
/// `tile`: `grid` holds what was coded so far, and `written` says which of its entries a
/// decoder would have decoded before this block.
pub(crate) fn find_in<F: Fn(usize, usize) -> bool>(
    grid: &Grid,
    written: F,
    tile: TileRect,
    at: (usize, usize, u32),
    allow_hp: bool,
) -> Stack {
    find_with(grid, (written, |_, _| false), tile, at, allow_hp)
}

/// [`find_in`] where blocks were searched without their mode ([`inter_mode::ANY`]): `new`
/// says which of those were then coded as `NEWMV`.
pub(crate) fn find_with<F: Fn(usize, usize) -> bool, N: Fn(usize, usize) -> bool>(
    grid: &Grid,
    (written, new): (F, N),
    tile: TileRect,
    (r, c, bsl): (usize, usize, u32),
    allow_hp: bool,
) -> Stack {
    let (cols, rows) = grid.dims();
    let mut f = Finder {
        grid,
        written,
        new,
        tile,
        r: r as isize,
        c: c as isize,
        n4: 1 << bsl,
        cols: cols as isize,
        rows: rows as isize,
        allow_hp,
        stack: Stack::default(),
        new_count: 0,
        found_match: false,
    };
    f.search();
    f.stack
}

struct Finder<'a, F, N> {
    grid: &'a Grid,
    written: F,
    new: N,
    tile: TileRect,
    r: isize,
    c: isize,
    /// `bw4` and `bh4`: square blocks only.
    n4: isize,
    cols: isize,
    rows: isize,
    allow_hp: bool,
    stack: Stack,
    new_count: usize,
    found_match: bool,
}

impl<F: Fn(usize, usize) -> bool, N: Fn(usize, usize) -> bool> Finder<'_, F, N> {
    /// The ordered steps of 7.10.2.
    fn search(&mut self) {
        self.scan_row(-1);
        let mut above = std::mem::take(&mut self.found_match);
        self.scan_col(-1);
        let mut left = std::mem::take(&mut self.found_match);
        if self.n4 <= 16 {
            self.scan_point(-1, self.n4);
        }
        above |= self.found_match;
        let close = usize::from(above) + usize::from(left);
        let nearest = self.stack.found;
        let new = self.new_count;
        for w in self.stack.weights.iter_mut().take(nearest) {
            *w += REF_CAT_LEVEL;
        }
        self.stack.zero_ctx = 0;
        self.scan_point(-1, -1);
        above |= std::mem::take(&mut self.found_match);
        self.scan_row(-3);
        above |= std::mem::take(&mut self.found_match);
        self.scan_col(-3);
        left |= std::mem::take(&mut self.found_match);
        if self.n4 > 1 {
            self.scan_row(-5);
            above |= std::mem::take(&mut self.found_match);
        }
        if self.n4 > 1 {
            self.scan_col(-5);
            left |= std::mem::take(&mut self.found_match);
        }
        let total = usize::from(above) + usize::from(left);
        self.sort(0, nearest);
        self.sort(nearest, self.stack.found);
        if self.stack.found < 2 {
            self.extra_search();
        }
        self.contexts_and_clamping(close, total, new);
    }

    /// `is_inside( r, c )`: the candidate lies in the tile.
    fn inside(&self, r: isize, c: isize) -> bool {
        self.tile.inside(r, c)
    }

    fn entry(&self, r: isize, c: isize) -> Entry {
        self.grid.entry(r as usize, c as usize)
    }

    /// The scan row process (7.10.2.2).
    fn scan_row(&mut self, delta_row: isize) {
        let end4 = self.n4.min(self.cols - self.c).min(16);
        let step16 = self.n4 >= 16;
        let (mut delta_row, mut delta_col) = (delta_row, 0);
        if delta_row.abs() > 1 {
            delta_row += self.r & 1;
            delta_col = 1 - (self.c & 1);
        }
        let mut i = 0;
        while i < end4 {
            let (mr, mc) = (self.r + delta_row, self.c + delta_col + i);
            if !self.inside(mr, mc) {
                break;
            }
            let mut len = self.n4.min(1 << self.entry(mr, mc).size);
            if delta_row.abs() > 1 {
                len = len.max(2);
            }
            if step16 {
                len = len.max(4);
            }
            self.add(mr, mc, len as u32 * 2);
            i += len;
        }
    }

    /// The scan col process (7.10.2.3).
    fn scan_col(&mut self, delta_col: isize) {
        let end4 = self.n4.min(self.rows - self.r).min(16);
        let step16 = self.n4 >= 16;
        let (mut delta_row, mut delta_col) = (0, delta_col);
        if delta_col.abs() > 1 {
            delta_row = 1 - (self.r & 1);
            delta_col += self.c & 1;
        }
        let mut i = 0;
        while i < end4 {
            let (mr, mc) = (self.r + delta_row + i, self.c + delta_col);
            if !self.inside(mr, mc) {
                break;
            }
            let mut len = self.n4.min(1 << self.entry(mr, mc).size);
            if delta_col.abs() > 1 {
                len = len.max(2);
            }
            if step16 {
                len = len.max(4);
            }
            self.add(mr, mc, len as u32 * 2);
            i += len;
        }
    }

    /// The scan point process (7.10.2.4).
    fn scan_point(&mut self, delta_row: isize, delta_col: isize) {
        let (mr, mc) = (self.r + delta_row, self.c + delta_col);
        if self.inside(mr, mc) && (self.written)(mr as usize, mc as usize) {
            self.add(mr, mc, 4);
        }
    }

    /// The add reference motion vector process (7.10.2.7) and the search stack process
    /// (7.10.2.8): a candidate predicted from `LAST_FRAME` adds its vector or its weight.
    fn add(&mut self, mr: isize, mc: isize, weight: u32) {
        let e = self.entry(mr, mc);
        if !e.inter {
            return;
        }
        let mv = self.lower(e.mv);
        let any = e.y_mode == inter_mode::ANY && (self.new)(mr as usize, mc as usize);
        if e.y_mode == inter_mode::NEWMV || any {
            self.new_count += 1;
        }
        self.found_match = true;
        let s = &mut self.stack;
        if let Some(i) = s.mvs.iter().take(s.found).position(|&m| m == mv) {
            if let Some(w) = s.weights.get_mut(i) {
                *w += weight;
            }
        } else if s.found < MAX_STACK {
            if let (Some(m), Some(w)) = (s.mvs.get_mut(s.found), s.weights.get_mut(s.found)) {
                (*m, *w) = (mv, weight);
            }
            s.found += 1;
        }
    }

    /// The lower precision process (7.10.2.10).
    fn lower(&self, mut mv: Mv) -> Mv {
        if !self.allow_hp {
            for v in &mut mv {
                if *v & 1 != 0 {
                    *v -= v.signum();
                }
            }
        }
        mv
    }

    /// The sorting process (7.10.2.11): a stable bubble sort by weight, heaviest first.
    fn sort(&mut self, start: usize, end: usize) {
        let mut end = end;
        while end > start {
            let mut new_end = start;
            for idx in start + 1..end {
                let (a, b) = (self.weight(idx - 1), self.weight(idx));
                if a < b {
                    self.stack.weights.swap(idx - 1, idx);
                    self.stack.mvs.swap(idx - 1, idx);
                    new_end = idx;
                }
            }
            end = new_end;
        }
    }

    fn weight(&self, idx: usize) -> u32 {
        self.stack.weights.get(idx).copied().unwrap_or(0)
    }

    /// The extra search process (7.10.2.12) and the add extra MV candidate process
    /// (7.10.2.13) for single prediction, then the global (zero) vectors up to two entries.
    fn extra_search(&mut self) {
        let w4 = self.n4.min(16).min(self.cols - self.c);
        let h4 = self.n4.min(16).min(self.rows - self.r);
        let num4x4 = w4.min(h4);
        for pass in 0..2 {
            let mut idx = 0;
            while idx < num4x4 && self.stack.found < 2 {
                let (mr, mc) = if pass == 0 {
                    (self.r - 1, self.c + idx)
                } else {
                    (self.r + idx, self.c - 1)
                };
                if !self.inside(mr, mc) {
                    break;
                }
                let e = self.entry(mr, mc);
                let s = &mut self.stack;
                if e.inter && !s.mvs.iter().take(s.found).any(|&m| m == e.mv) {
                    if let (Some(m), Some(w)) = (s.mvs.get_mut(s.found), s.weights.get_mut(s.found))
                    {
                        (*m, *w) = (e.mv, 2);
                    }
                    s.found += 1;
                }
                idx += 1 << e.size;
            }
        }
        for m in self.stack.mvs.iter_mut().take(2).skip(self.stack.found) {
            *m = [0, 0];
        }
    }

    /// The context and clamping process (7.10.2.14).
    fn contexts_and_clamping(&mut self, close: usize, total: usize, new: usize) {
        let found = self.stack.found;
        for idx in 0..found {
            let z = if idx + 1 < found {
                let (w0, w1) = (self.weight(idx), self.weight(idx + 1));
                if w0 >= REF_CAT_LEVEL {
                    usize::from(w1 < REF_CAT_LEVEL)
                } else {
                    2
                }
            } else {
                0
            };
            if let Some(d) = self.stack.drl.get_mut(idx) {
                *d = z;
            }
        }
        let border = MV_BORDER + (self.n4 as i32) * 32;
        let to_top = -(self.r as i32 * 32);
        let to_bottom = (self.rows - self.n4 - self.r) as i32 * 32;
        let to_left = -(self.c as i32 * 32);
        let to_right = (self.cols - self.n4 - self.c) as i32 * 32;
        for m in self.stack.mvs.iter_mut().take(found) {
            m[0] = m[0].clamp(to_top - border, to_bottom + border);
            m[1] = m[1].clamp(to_left - border, to_right + border);
        }
        let s = &mut self.stack;
        (s.new_ctx, s.ref_ctx) = match close {
            0 => (total.min(1), total),
            1 => (3 - new.min(1), 2 + total),
            _ => (5 - new.min(1), 5),
        };
    }
}

#[cfg(test)]
mod tests;
