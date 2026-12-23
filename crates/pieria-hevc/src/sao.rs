//! Sample adaptive offset (ITU-T H.265, 8.7.3): each coding tree block's samples, after
//! deblocking, moved by a band offset or an edge offset as its parameters say.

use pieria_headers::hevc::{Pps, Sps};

use crate::layout::Layout;
use crate::picture::{Cell, Current, NO_SLICE};
use crate::plane::Plane;

/// `hPos` and `vPos` by `SaoEoClass` (table 8-13): the two neighbours an edge offset compares
/// a sample with.
const NEIGHBOURS: [[[i32; 2]; 2]; 4] = [
    [[-1, 0], [1, 0]],
    [[0, -1], [0, 1]],
    [[-1, -1], [1, 1]],
    [[1, -1], [-1, 1]],
];

/// What the filter reads besides the picture.
pub(crate) struct SampleOffset<'a> {
    pub(crate) lay: &'a Layout,
    pub(crate) sps: &'a Sps,
    pub(crate) pps: &'a Pps,
}

impl SampleOffset<'_> {
    /// Applies the offsets to `pic`, reading the deblocked samples from `before`, which is
    /// made a copy of its planes first. Does nothing if no block of the picture has offsets.
    pub(crate) fn run(&self, pic: &mut Current, before: &mut [Plane; 3]) {
        if pic.sao.iter().all(|s| s.kind == [0; 3]) {
            return;
        }
        for (to, from) in before.iter_mut().zip(&pic.planes) {
            to.clone_from(from);
        }
        // Samples left as they are can only be there with PCM or lossless coding units.
        let exempt = self.pps.transquant_bypass_enabled
            || self.sps.pcm.is_some_and(|p| p.pcm_loop_filter_disabled);
        for rs in 0..self.lay.ctbs() {
            let sao = pic.sao.get(rs).copied().unwrap_or_default();
            let crossing = self.crossing(pic, rs);
            for c in 0..3 {
                let (kind, band, class, offsets) = (
                    sao.kind.get(c).copied().unwrap_or(0),
                    sao.band.get(c).copied().unwrap_or(0),
                    sao.class.get(c).copied().unwrap_or(0),
                    sao.offsets.get(c).copied().unwrap_or_default(),
                );
                if kind == 0 {
                    continue;
                }
                let ctb = Block {
                    rs,
                    c,
                    exempt,
                    crossing,
                };
                if kind == 1 {
                    self.band(pic, before, &ctb, band, offsets);
                } else {
                    self.edge(pic, before, &ctb, class, offsets);
                }
            }
        }
    }

    /// For each of the nine coding tree blocks around `rs` (itself in the middle), whether
    /// edge offsets of `rs` may read its samples: it is in the picture, and the offsets may
    /// cross between the two blocks' slices and tiles.
    fn crossing(&self, pic: &Current, rs: usize) -> [[bool; 3]; 3] {
        let wide = self.lay.ctbs_wide;
        let (x, y) = ((rs % wide) as i32, (rs / wide) as i32);
        let slice = |at: usize| pic.ctb_slice.get(at).copied().unwrap_or(NO_SLICE);
        let across = |at: usize| pic.slice_of(at).is_some_and(|s| s.filter_across);
        let tiles_cross = self
            .pps
            .tiles
            .as_ref()
            .is_none_or(|t| t.loop_filter_across_tiles_enabled);
        let mut out = [[false; 3]; 3];
        for (dy, row) in out.iter_mut().enumerate() {
            for (dx, ok) in row.iter_mut().enumerate() {
                let (nx, ny) = (x + dx as i32 - 1, y + dy as i32 - 1);
                if nx < 0 || ny < 0 || nx as usize >= wide || ny as usize >= self.lay.ctbs_high {
                    continue;
                }
                let n = ny as usize * wide + nx as usize;
                if slice(n) == NO_SLICE {
                    continue;
                }
                // Between slices, the later of the two decides.
                let ts = |at: usize| self.lay.rs_to_ts.get(at).copied().unwrap_or(0);
                let later = if ts(n) < ts(rs) { rs } else { n };
                let slices = slice(n) == slice(rs) || across(later);
                let tiles = self.lay.tile_of(n) == self.lay.tile_of(rs) || tiles_cross;
                *ok = slices && tiles;
            }
        }
        out
    }

    /// The samples of block `b`'s component: its place and size in the plane.
    fn area(&self, b: &Block, plane: &Plane) -> [usize; 4] {
        let sub = usize::from(b.c > 0);
        let size = (1usize << self.lay.ctb_log2) >> sub;
        let wide = self.lay.ctbs_wide;
        let (x, y) = ((b.rs % wide) * size, (b.rs / wide) * size);
        [
            x,
            y,
            size.min(plane.width - x.min(plane.width)),
            size.min(plane.height - y.min(plane.height)),
        ]
    }

    /// Whether the sample at (`x`, `y`) of block `b`'s component is left as it is: in a PCM
    /// coding unit with its loop filter off, or a lossless one.
    #[inline]
    fn kept(&self, pic: &Current, b: &Block, x: usize, y: usize) -> bool {
        let sub = usize::from(b.c > 0);
        b.exempt && pic.cell(x << sub, y << sub).has(Cell::UNFILTERED)
    }

    /// A band offset (8-414 and 8-415): four bands of sample values from `position`, each
    /// with its offset.
    fn band(
        &self,
        pic: &mut Current,
        before: &[Plane; 3],
        b: &Block,
        position: u8,
        offsets: [i16; 4],
    ) {
        let mut table = [0i16; 32];
        for (k, &o) in offsets.iter().enumerate() {
            if let Some(t) = table.get_mut((k + usize::from(position)) & 31) {
                *t = o;
            }
        }
        let shift = pic.bit_depth - 5;
        let most = (1i32 << pic.bit_depth) - 1;
        let Some(from) = before.get(b.c) else {
            return;
        };
        let [x0, y0, w, h] = self.area(b, from);
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                if self.kept(pic, b, x, y) {
                    continue;
                }
                let v = from.get(x, y);
                let offset = table.get(usize::from(v >> shift)).copied().unwrap_or(0);
                if let Some(plane) = pic.planes.get_mut(b.c) {
                    plane.set(
                        x,
                        y,
                        (i32::from(v) + i32::from(offset)).clamp(0, most) as u16,
                    );
                }
            }
        }
    }

    /// An edge offset (8-411 to 8-413): each sample compared with two neighbours along
    /// `class`'s direction, and offset by whether it is a valley, a peak or a step.
    fn edge(
        &self,
        pic: &mut Current,
        before: &[Plane; 3],
        b: &Block,
        class: u8,
        offsets: [i16; 4],
    ) {
        let Some(from) = before.get(b.c) else {
            return;
        };
        let [[ax, ay], [bx, by]] = NEIGHBOURS
            .get(usize::from(class))
            .copied()
            .unwrap_or_default();
        let most = (1i32 << pic.bit_depth) - 1;
        let [x0, y0, w, h] = self.area(b, from);
        let size = (1usize << self.lay.ctb_log2) >> usize::from(b.c > 0);
        // Which of the nine blocks a neighbouring sample falls in, along one axis.
        let third = |at: i32, first: usize| match at {
            _ if at < first as i32 => 0,
            _ if at >= (first + size) as i32 => 2,
            _ => 1,
        };
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let neighbour = |dx: i32, dy: i32| {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    let ok = b
                        .crossing
                        .get(third(ny, y0))
                        .and_then(|r| r.get(third(nx, x0)))
                        .copied()
                        .unwrap_or(false);
                    (ok && (nx as usize) < from.width && (ny as usize) < from.height)
                        .then(|| i32::from(from.get(nx as usize, ny as usize)))
                };
                let (Some(n0), Some(n1)) = (neighbour(ax, ay), neighbour(bx, by)) else {
                    continue;
                };
                if self.kept(pic, b, x, y) {
                    continue;
                }
                let v = i32::from(from.get(x, y));
                let offset = match (v - n0).signum() + (v - n1).signum() {
                    -2 => offsets[0],
                    -1 => offsets[1],
                    1 => offsets[2],
                    2 => offsets[3],
                    _ => continue,
                };
                if let Some(plane) = pic.planes.get_mut(b.c) {
                    plane.set(x, y, (v + i32::from(offset)).clamp(0, most) as u16);
                }
            }
        }
    }
}

/// A coding tree block's component being filtered.
struct Block {
    rs: usize,
    c: usize,
    exempt: bool,
    crossing: [[bool; 3]; 3],
}

#[cfg(test)]
mod tests;
