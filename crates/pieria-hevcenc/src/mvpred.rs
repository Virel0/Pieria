//! The motion a block may take from its neighbours (ITU-T H.265, 8.5.3.2.2 to 8.5.3.2.7): the
//! merge candidates, and the predictors of a vector of its own; and from the motion of another
//! picture in time (8.5.3.2.8 and 8.5.3.2.9). Each list holds one picture.

use crate::cu::{Cell, Motion, Mv};
use crate::params::{Kind, PAST_LIST};

/// The pictures a slice is predicted from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lists {
    /// The slice's kind.
    pub(crate) kind: Kind,
    /// The picture's order count.
    pub(crate) order: i32,
    /// The order counts of list 0's picture and list 1's.
    pub(crate) refs: [i32; 2],
}

/// The picture whose motion predicts a slice's (`ColPic`).
pub(crate) struct Past<'a> {
    /// The pictures it was predicted from itself.
    pub(crate) lists: Lists,
    /// The motion of its block at a luma sample whose place is a multiple of 16.
    pub(crate) motion: &'a dyn Fn([usize; 2]) -> Motion,
    /// The pictures' size.
    pub(crate) size: [usize; 2],
    /// The coding tree blocks' size.
    pub(crate) ctu_log2: u32,
}

impl Past<'_> {
    /// The vector into the picture list `list` of `lists` holds (8.5.3.2.8) for the block of
    /// `n` samples at (`x`, `y`): that of the block past its lower right corner, unless that
    /// is in another row of coding tree blocks, or else of the one in its middle, scaled to
    /// the distance.
    pub(crate) fn vector(
        &self,
        lists: &Lists,
        list: usize,
        [x, y]: [usize; 2],
        n: usize,
    ) -> Option<Mv> {
        let at = |x: usize, y: usize| self.scaled(lists, list, (self.motion)([x & !15, y & !15]));
        let [wide, high] = self.size;
        let near = y >> self.ctu_log2 == (y + n) >> self.ctu_log2 && y + n < high && x + n < wide;
        let corner = near.then(|| at(x + n, y + n)).flatten();
        corner.or_else(|| at(x + n / 2, y + n / 2))
    }

    /// The vector of `motion`, of a block of this picture, that stands for one into list
    /// `list` of `lists` (8.5.3.2.9).
    fn scaled(&self, lists: &Lists, list: usize, motion: Motion) -> Option<Mv> {
        // Where the block has two and any picture of the slice's comes after it, that of the
        // list this picture isn't in.
        let backward = lists.kind == Kind::B && lists.refs.iter().any(|&r| r > lists.order);
        let from = match [0, 1].map(|l| motion.uses(l)) {
            [false, false] => return None,
            [true, false] => 0,
            [false, true] => 1,
            [true, true] if backward => 1 - PAST_LIST,
            [true, true] => list,
        };
        let (mv, order) = (motion.mv.get(from)?, self.lists.refs.get(from)?);
        let apart = self.lists.order.wrapping_sub(*order);
        let to = lists.order.wrapping_sub(*lists.refs.get(list)?);
        Some(if apart == to {
            *mv
        } else {
            scaled(*mv, apart, to)
        })
    }
}

/// The motion of the block that holds luma sample (`x`, `y`), if it is coded already and
/// predicted from another picture.
fn motion(cell: &impl Fn(isize, isize) -> Cell, x: isize, y: isize) -> Option<Motion> {
    let cell = cell(x, y);
    (cell.there() && cell.intra.is_none()).then_some(cell.motion)
}

/// The merge candidates (8.5.3.2.2) of the block of `n` samples at (`x`, `y`): `most` of
/// them. `cell` gives what is known of the block at a luma sample, and `past` a vector from
/// another picture's motion for a list, [`Past::vector`].
pub(crate) fn merge(
    lists: &Lists,
    cell: &impl Fn(isize, isize) -> Cell,
    past: &impl Fn(usize) -> Option<Mv>,
    [x, y]: [usize; 2],
    n: usize,
    most: usize,
) -> Vec<Motion> {
    let (x, y, n) = (x as isize, y as isize, n as isize);
    let a1 = motion(cell, x - 1, y + n - 1);
    let b1 = motion(cell, x + n - 1, y - 1).filter(|m| Some(*m) != a1);
    let b0 = motion(cell, x + n, y - 1).filter(|m| Some(*m) != motion(cell, x + n - 1, y - 1));
    let a0 = motion(cell, x - 1, y + n).filter(|m| Some(*m) != a1);
    let four = [a1, b1, b0, a0];
    let b2 = motion(cell, x - 1, y - 1).filter(|m| {
        let above = motion(cell, x + n - 1, y - 1);
        Some(*m) != a1 && Some(*m) != above && four.iter().flatten().count() < 4
    });
    let mut out: Vec<Motion> = four.into_iter().chain([b2]).flatten().collect();
    if out.len() < most {
        let b = lists.kind == Kind::B;
        let both = [past(0), if b { past(1) } else { None }];
        if both != [None; 2] {
            out.push(Motion {
                mv: both.map(Option::unwrap_or_default),
                refs: both.map(|mv| if mv.is_some() { 0 } else { -1 }),
            });
        }
    }
    let original = out.len();
    if lists.kind == Kind::B && original > 1 && original < most {
        combine(lists, &mut out, original, most);
    }
    while out.len() < most {
        out.push(Motion {
            mv: [[0; 2]; 2],
            refs: [0, if lists.kind == Kind::B { 0 } else { -1 }],
        });
    }
    out.truncate(most);
    out
}

/// Adds the candidates that pair one's list 0 with another's list 1 (8.5.3.2.4).
fn combine(lists: &Lists, out: &mut Vec<Motion>, original: usize, most: usize) {
    const PAIRS: [[usize; 2]; 12] = [
        [0, 1],
        [1, 0],
        [0, 2],
        [2, 0],
        [1, 2],
        [2, 1],
        [0, 3],
        [3, 0],
        [1, 3],
        [3, 1],
        [2, 3],
        [3, 2],
    ];
    for [first, second] in PAIRS.into_iter().take(original * (original - 1)) {
        if out.len() >= most {
            return;
        }
        let (Some(&a), Some(&b)) = (out.get(first), out.get(second)) else {
            continue;
        };
        let same = lists.refs[0] == lists.refs[1] && a.mv[0] == b.mv[1];
        if a.uses(0) && b.uses(1) && !same {
            out.push(Motion {
                mv: [a.mv[0], b.mv[1]],
                refs: [a.refs[0], b.refs[1]],
            });
        }
    }
}

/// `mv` scaled from a picture `from` order counts away to one `to` away (8-179 to 8-183).
fn scaled(mv: Mv, from: i32, to: i32) -> Mv {
    let (td, tb) = (from.clamp(-128, 127), to.clamp(-128, 127));
    if td == 0 {
        return mv;
    }
    let tx = (16384 + (td.abs() >> 1)) / td;
    let factor = ((tb * tx + 32) >> 6).clamp(-4096, 4095);
    mv.map(|v| {
        let product = factor * i32::from(v);
        let size = (product.abs() + 127) >> 8;
        (product.signum() * size).clamp(-32768, 32767) as i16
    })
}

/// A neighbour's vector into the picture `list` holds (`exact`), or failing that any of its
/// vectors, scaled to that picture's distance.
fn candidate(lists: &Lists, list: usize, neighbour: Option<Motion>, exact: bool) -> Option<Mv> {
    let m = neighbour?;
    let target = lists.refs.get(list).copied()?;
    for l in [list, 1 - list] {
        let (Some(&mv), Some(&order)) = (m.mv.get(l), lists.refs.get(l)) else {
            continue;
        };
        if !m.uses(l) {
            continue;
        }
        if order == target {
            return Some(mv);
        }
        if !exact {
            let apart = |from: i32| lists.order.wrapping_sub(from);
            return Some(scaled(mv, apart(order), apart(target)));
        }
    }
    None
}

/// The two predictors (8.5.3.2.6) of a vector into list `list` of the block of `n` samples at
/// (`x`, `y`), `cell` and `past` being as [`merge`] takes them.
pub(crate) fn predictors(
    lists: &Lists,
    cell: &impl Fn(isize, isize) -> Cell,
    past: &impl Fn(usize) -> Option<Mv>,
    [x, y]: [usize; 2],
    n: usize,
    list: usize,
) -> [Mv; 2] {
    let (x, y, n) = (x as isize, y as isize, n as isize);
    let left = [motion(cell, x - 1, y + n), motion(cell, x - 1, y + n - 1)];
    let scaling = left.iter().any(Option::is_some);
    let above = [
        motion(cell, x + n, y - 1),
        motion(cell, x + n - 1, y - 1),
        motion(cell, x - 1, y - 1),
    ];
    let first = |from: &[Option<Motion>], exact: bool| {
        from.iter().find_map(|&m| candidate(lists, list, m, exact))
    };
    let mut a = first(&left, true).or_else(|| first(&left, false));
    let mut b = first(&above, true);
    if !scaling {
        if a.is_none() {
            a = b;
        }
        b = first(&above, false);
    }
    let mut out = [[0; 2]; 2];
    let b = b.filter(|b| a != Some(*b));
    let last = if a.is_none() || b.is_none() {
        past(list)
    } else {
        None
    };
    let found = [a, b, last].into_iter().flatten();
    for (to, mv) in out.iter_mut().zip(found) {
        *to = mv;
    }
    out
}

#[cfg(test)]
mod tests;
