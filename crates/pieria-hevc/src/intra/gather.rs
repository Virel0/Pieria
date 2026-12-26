//! The samples around an intra block, gathered from the picture and the slice's neighbours, and
//! the prediction from them (ITU-T H.265, 8.4.4.2.1 and 8.4.4.2.2).

use super::Around;
use crate::inter::put::Target;
use crate::picture::Cell;
use crate::plane::of_either;
use crate::slice::SliceDecoder;
use crate::tools::Tool;

impl SliceDecoder<'_> {
    /// Predicts the block at (`x`, `y`) of component `c`, `1 << log2` of its samples across,
    /// in intra `mode`, from the samples decoded around it.
    pub(crate) fn predict_intra(&mut self, c: usize, x: usize, y: usize, log2: u32, mode: u8) {
        let n = 1usize << log2;
        let depth = self.p.bit_depth;
        let distance = (i32::from(mode) - 26)
            .abs()
            .min((i32::from(mode) - 10).abs());
        let threshold = match n {
            8 => 7,
            16 => 1,
            _ => 0,
        };
        let smooth = c == 0 && mode != 1 && n != 4 && distance > threshold;
        // The DC mode, and those between straight across and straight down, read no further than
        // the block's own columns and lines, but for smoothing, which reads one sample more.
        let far = smooth || !matches!(mode, 1 | 10..=26);
        // The room is lent, as filling it with zeros for each block takes longer than most fill it.
        let empty = || Box::new(Around { line: [0; 129], n });
        let mut around = self.scratch.around.take().unwrap_or_else(empty);
        around.n = n;
        self.gather(&mut around, c, x, y, far);
        if smooth {
            let strong = self.sps.strong_intra_smoothing_enabled && n == 32;
            let tool = if around.smooth(strong, depth) {
                Tool::IntraStrong
            } else {
                Tool::IntraSmoothed
            };
            self.tools.hit(tool);
        }
        if let Some(plane) = self.pic.planes.get_mut(c) {
            let (at, stride) = (plane.at(x, y), plane.width);
            of_either!(&mut plane.samples, d => {
                let to = Target { data: d, at, stride };
                around.predict(mode, c == 0 && n < 32, depth, to);
            });
        }
        self.scratch.around = Some(around);
        self.count_intra(mode, n);
    }

    /// Takes the samples `around` the block at (`x`, `y`) of component `c`, those that may not be
    /// used filled in (8.4.4.2.2). Without `far`, those beyond the block's own columns and lines
    /// may hold anything.
    fn gather(&mut self, around: &mut Around, c: usize, x: usize, y: usize, far: bool) {
        let (sub, n) = (usize::from(c > 0), around.n);
        let Some(plane) = self.pic.planes.get(c) else {
            return;
        };
        // Whether the sample at (`sx`, `sy`) of the component is decoded and in the slice and
        // tile.
        let there = |sx: usize, sy: usize| {
            self.available(x << sub, y << sub, (sx << sub) as i32, (sy << sub) as i32)
        };
        // The blocks of `n` around are each one of the quadtree's, so decoded whole or not at
        // all: how many samples there are to use below left, left, above and above right. Those
        // left and above in the same coding tree block are always there.
        let mask = (1usize << (self.p.ctb_log2 - sub as u32)) - 1;
        let (in_x, in_y) = (x & mask != 0, y & mask != 0);
        let left = in_x || (x > 0 && there(x - 1, y));
        let top = in_y || (y > 0 && there(x, y - 1));
        let corner = (in_x && in_y) || (x > 0 && y > 0 && there(x - 1, y - 1));
        let whole = left && top && corner && !self.pps.constrained_intra_pred;
        // Those further on also fill in for nearer ones that aren't there.
        let far = far || !whole;
        // A row of coding tree blocks further down is decoded later.
        let below = far && x > 0 && (y + n) & mask != 0 && there(x - 1, y + n);
        let right = far && y > 0 && there(x + n, y - 1);
        let below = if below {
            n.min(plane.height - y - n)
        } else {
            0
        };
        let right = if right { n.min(plane.width - x - n) } else { 0 };
        if left {
            let at = plane.at(x - 1, y);
            of_either!(&plane.samples, d => {
                around.up(d.get(at..).unwrap_or_default(), plane.width, n + below);
            });
        }
        if y > 0 {
            let (above, at) = self.pic.undeblocked(c, y - 1, self.p.ctb_log2 - sub as u32);
            of_either!(above, d => {
                around.along(d.get(at..at + plane.width).unwrap_or_default(), x, n + right);
            });
        }
        if whole {
            if far {
                around.extend(n + below, n + right);
            }
            return;
        }
        let none = |there: bool| if there { 0 } else { n };
        let gaps = [
            0..n - below,
            n..n + none(left),
            2 * n..2 * n + usize::from(!corner),
            2 * n + 1..2 * n + 1 + none(top),
            3 * n + 1 + right..4 * n + 1,
        ];
        if self.pps.constrained_intra_pred {
            let mut available = [true; 129];
            for gap in gaps {
                available.get_mut(gap).unwrap_or_default().fill(false);
            }
            self.hide_inter(&mut available, [x, y], sub, n);
            around.substitute(&available, self.p.bit_depth);
        } else if gaps.iter().any(|g| !g.is_empty()) {
            around.bridge(gaps, self.p.bit_depth);
        }
    }

    /// Takes out of the `available` samples around a block those that aren't intra predicted,
    /// which constrained intra prediction may not use.
    fn hide_inter(
        &mut self,
        available: &mut [bool; 129],
        [x, y]: [usize; 2],
        sub: usize,
        n: usize,
    ) {
        let mut hidden = false;
        for (i, a) in available
            .iter_mut()
            .enumerate()
            .take(4 * n + 1)
            .filter(|(_, a)| **a)
        {
            let (sx, sy) = if i < 2 * n {
                (x.wrapping_sub(1), y + 2 * n - 1 - i)
            } else {
                ((x + i).wrapping_sub(2 * n + 1), y.wrapping_sub(1))
            };
            if !self.pic.cell(sx << sub, sy << sub).has(Cell::INTRA) {
                (*a, hidden) = (false, true);
            }
        }
        if hidden {
            self.tools.hit(Tool::ConstrainedIntra);
        }
    }

    fn count_intra(&mut self, mode: u8, n: usize) {
        self.tools.hit(match mode {
            0 => Tool::IntraPlanar,
            1 => Tool::IntraDc,
            _ => Tool::IntraAngular,
        });
        self.tools.hit(match n {
            4 => Tool::Intra4,
            8 => Tool::Intra8,
            16 => Tool::Intra16,
            _ => Tool::Intra32,
        });
    }
}
