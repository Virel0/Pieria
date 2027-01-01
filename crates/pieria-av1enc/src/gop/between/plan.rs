//! The order a group's pictures are coded and shown in, and how many a group holds.

use crate::encoder::Settings;

/// One step of a group's coding.
#[derive(Debug, Clone, Copy)]
pub(super) enum Step {
    /// Code `picture` of the group from `last`, and from `back` too if there is one, each a
    /// picture of the group or, for none, the last of the group before. `depth` is none for
    /// the group's last picture, and `leaf` set for a picture nothing predicts from.
    Code {
        picture: usize,
        last: Option<usize>,
        back: Option<usize>,
        depth: Option<usize>,
        leaf: bool,
    },
    /// Show `picture`, coded before.
    Show { picture: usize },
}

/// The steps for the pictures after `lo` and before `hi`, both coded.
fn middles(lo: Option<usize>, hi: usize, depth: usize, out: &mut Vec<Step>) {
    let first = lo.map_or(0, |lo| lo + 1);
    if hi <= first {
        return;
    }
    let picture = (first + hi) / 2;
    let leaf = hi - first == 1;
    out.push(Step::Code {
        picture,
        last: lo,
        back: Some(hi),
        depth: Some(depth),
        leaf,
    });
    middles(lo, picture, depth + 1, out);
    if !leaf {
        out.push(Step::Show { picture });
    }
    middles(Some(picture), hi, depth + 1, out);
}

/// The steps of a group of `count` pictures.
pub(super) fn steps(count: usize) -> Vec<Step> {
    let last = count - 1;
    let mut out = vec![Step::Code {
        picture: last,
        last: None,
        back: None,
        depth: None,
        leaf: false,
    }];
    middles(None, last, 0, &mut out);
    if count > 1 {
        out.push(Step::Show { picture: last });
    }
    out
}

/// What a sample of a group's last picture may be left with by its search, in hundredths
/// at 8 bits, for the next group to hold as many pictures; past it the next holds half as
/// many, and under three fifths of it twice as many.
const HARD: u64 = 200;

/// How many pictures the group after one of `count` may hold, whose last picture's search
/// was left with the sum of absolute differences `sad`: half as many where a sample is left
/// with much, twice as many where with little.
pub(super) fn bears(shape: Settings, count: usize, sad: u64) -> usize {
    let samples = u64::from(shape.width) * u64::from(shape.height);
    let each = (sad * 100 / samples.max(1)) >> shape.bit_depth.saturating_sub(8);
    if each > HARD {
        (count / 2).max(1)
    } else if each * 5 < HARD * 3 {
        count * 2
    } else {
        count
    }
}
