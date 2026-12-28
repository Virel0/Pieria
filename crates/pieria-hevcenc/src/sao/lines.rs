//! Sample adaptive offset a line of a block at a time: sorting samples into categories, for
//! sums or for their offsets.

use super::Plan;
use crate::sample::Sample;

/// How many samples come before the picture's first in the lines given.
pub(super) const AHEAD: usize = 1;

/// The widest block.
const MOST: usize = 64;

/// How many samples a category has, and how much the picture is above them, added up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Sum {
    pub(super) count: i32,
    pub(super) above: i32,
}

/// A plane's block sorted along each of the four lines, into the samples lower than both
/// neighbours, lower than one and like the other, higher than one, and higher than both.
pub(super) type Sums = [[Sum; 4]; 4];

/// A block's samples of a line: from `from` up to `to`, in a picture `wide` across.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reach {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) wide: usize,
}

/// A block's samples of a line with those to compare them with.
struct Compared<'a, T> {
    /// The first of them in the picture's line.
    from: usize,
    line: &'a [T],
    /// The neighbours on one side and on the other.
    sides: [&'a [T]; 2],
}

/// The samples of a line of direction `class` that have both neighbours in the picture, by
/// table 8-13. `around` has the line above, the line and the line below, each from
/// [`AHEAD`] before the picture on, and nothing where there is no such line.
fn compared<T: Sample>(around: [&[T]; 3], reach: Reach, class: u8) -> Option<Compared<'_, T>> {
    let [above, line, below] = around;
    let (first, second, left, right) = match class {
        0 => (line, line, 0, 2),
        1 => (above, below, 1, 1),
        2 => (above, below, 0, 2),
        _ => (above, below, 2, 0),
    };
    let (from, to) = if class == 1 {
        (reach.from, reach.to)
    } else {
        (reach.from.max(1), reach.to.min(reach.wide - 1))
    };
    let at = |line: &'_ [T], by: usize| -> Option<std::ops::Range<usize>> {
        let range = from + by..to + by;
        (from < to && line.len() >= range.end).then_some(range)
    };
    Some(Compared {
        from,
        line: line.get(at(line, AHEAD)?)?,
        sides: [
            first.get(at(first, left)?)?,
            second.get(at(second, right)?)?,
        ],
    })
}

/// How each sample of `c` stands to its neighbours: how many it is above, less how many it
/// is under.
#[inline(always)]
fn stands<T: Sample>(c: &Compared<'_, T>, out: &mut [i16; MOST]) {
    let sides = c.sides[0].iter().zip(c.sides[1]);
    for (o, (&v, (&a, &b))) in out.iter_mut().zip(c.line.iter().zip(sides)) {
        let v = Into::<i32>::into(v) as i16;
        let sign = |other: T| {
            let other = Into::<i32>::into(other) as i16;
            i16::from(v > other) - i16::from(v < other)
        };
        *o = sign(a) + sign(b);
    }
}

/// How the samples of each category stand to their neighbours, as [`stands`] says.
const KINDS: [i16; 4] = [-2, -1, 1, 2];

/// Adds a line's samples to `sums`, `source` being the picture's line.
pub(super) fn sum<T: Sample>(sums: &mut Sums, source: &[T], around: [&[T]; 3], reach: Reach) {
    let mut apart = [0i16; MOST];
    let line = around[1].get(reach.from + AHEAD..reach.to + AHEAD);
    let (Some(line), Some(source)) = (line, source.get(reach.from..reach.to)) else {
        return;
    };
    for (a, (&s, &v)) in apart.iter_mut().zip(source.iter().zip(line)) {
        *a = (Into::<i32>::into(s) - Into::<i32>::into(v)) as i16;
    }
    for (class, sums) in sums.iter_mut().enumerate() {
        let Some(c) = compared(around, reach, class as u8) else {
            continue;
        };
        let mut stand = [0i16; MOST];
        stands(&c, &mut stand);
        let count = c.line.len();
        let apart = apart.get(c.from - reach.from..).unwrap_or_default();
        let (Some(stand), Some(apart)) = (stand.get(..count), apart.get(..count)) else {
            continue;
        };
        for (sum, kind) in sums.iter_mut().zip(KINDS) {
            let (mut count, mut above) = (0i16, 0i32);
            for (&s, &a) in stand.iter().zip(apart) {
                let mask = -i16::from(s == kind);
                count -= mask;
                above += i32::from(a & mask);
            }
            sum.count += i32::from(count);
            sum.above += above;
        }
    }
}

/// Adds `plan`'s offsets to a block's samples of a line, `out`, which starts at the
/// picture's first; `around` has the line as it was, as [`compared`] takes it.
pub(super) fn add<T: Sample>(
    plan: Plan,
    around: [&[T]; 3],
    reach: Reach,
    depth: u32,
    out: &mut [T],
) {
    let compared = plan.class.and_then(|class| compared(around, reach, class));
    let Some(c) = compared else {
        return;
    };
    let most = ((1i32 << depth) - 1) as i16;
    let mut stand = [0i16; MOST];
    stands(&c, &mut stand);
    let [a, b, d, e] = plan.by.map(i16::from);
    let out = out.get_mut(c.from..).unwrap_or_default();
    for ((o, &v), &s) in out.iter_mut().zip(c.line).zip(&stand) {
        let pick = |kind: i16, by: i16| -i16::from(s == kind) & by;
        let by = pick(-2, a) | pick(-1, b) | pick(1, d) | pick(2, e);
        let v = Into::<i32>::into(v) as i16;
        *o = T::of(i32::from((v + by).clamp(0, most)));
    }
}
