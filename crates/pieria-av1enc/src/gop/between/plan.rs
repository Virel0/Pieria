//! The order a group's pictures are coded and shown in.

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
