//! Motion vector prediction (ITU-T H.264, 8.4.1.1 to 8.4.1.3) with one reference picture to a
//! list and partitions of 8x8 blocks at least.

use crate::mb::{BOTH, Lists, Split, Vector};

/// A neighbouring block, as the prediction of one list's vectors sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Motion {
    /// Outside the picture, or not coded yet.
    #[default]
    Absent,
    /// Intra, or predicted from the other list alone.
    Without,
    Moves(Vector),
}

/// The 8x8 blocks around a macroblock.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Around {
    /// The left macroblock's right two, from the top.
    pub(crate) left: [Motion; 2],
    /// The lower two of the macroblock above, from the left.
    pub(crate) above: [Motion; 2],
    /// The lower left one of the macroblock above and right.
    pub(crate) above_right: Motion,
    /// The lower right one of the macroblock above and left.
    pub(crate) above_left: Motion,
}

/// The middle one of three.
fn median(a: i16, b: i16, c: i16) -> i16 {
    a.max(b).min(a.min(b).max(c))
}

/// The prediction from neighbours A, B and C, or D where C is absent (8.4.1.3.1).
fn general(a: Motion, b: Motion, c: Motion) -> Vector {
    if b == Motion::Absent && c == Motion::Absent {
        // B and C stand for A, which gives A, or zero where it moves nowhere.
        return match a {
            Motion::Moves(v) => v,
            _ => [0; 2],
        };
    }
    match (a, b, c) {
        (Motion::Moves(v), Motion::Absent | Motion::Without, Motion::Absent | Motion::Without)
        | (Motion::Absent | Motion::Without, Motion::Moves(v), Motion::Absent | Motion::Without)
        | (Motion::Absent | Motion::Without, Motion::Absent | Motion::Without, Motion::Moves(v)) => {
            v
        }
        _ => {
            let of = |m| match m {
                Motion::Moves(v) => v,
                _ => [0; 2],
            };
            let ([ax, ay], [bx, by], [cx, cy]) = (of(a), of(b), of(c));
            [median(ax, bx, cx), median(ay, by, cy)]
        }
    }
}

impl Around {
    /// The prediction of the vector of the partition of a macroblock split as `split` whose
    /// first 8x8 block is `first`, `own` being the blocks of the partitions before it.
    pub(crate) fn predict(&self, split: Split, first: usize, own: &[Motion; 4]) -> Vector {
        let [own0, own1, own2, _] = *own;
        let ([left0, left1], [above0, above1]) = (self.left, self.above);
        let or = |c: Motion, d: Motion| if c == Motion::Absent { d } else { c };
        let right = or(self.above_right, above0);
        match (split, first) {
            (Split::Rows, 0) => match above0 {
                Motion::Moves(v) => v,
                _ => general(left0, above0, or(self.above_right, self.above_left)),
            },
            (Split::Rows, _) => match left1 {
                Motion::Moves(v) => v,
                _ => general(left1, own0, left0),
            },
            (Split::Columns, 0) => match left0 {
                Motion::Moves(v) => v,
                _ => general(left0, above0, or(above1, self.above_left)),
            },
            (Split::Columns, _) => match right {
                Motion::Moves(v) => v,
                _ => general(own0, above1, right),
            },
            (Split::Quarters, 0) => general(left0, above0, or(above1, self.above_left)),
            (Split::Quarters, 1) => general(own0, above1, right),
            (Split::Quarters, 2) => general(left1, own0, own1),
            (Split::Quarters, _) => general(own2, own1, own0),
            _ => general(left0, above0, or(self.above_right, self.above_left)),
        }
    }

    /// The vector of P_Skip (8.4.1.1).
    pub(crate) fn skip(&self) -> Vector {
        let ([left, _], [above, _]) = (self.left, self.above);
        let still = |m| matches!(m, Motion::Absent | Motion::Moves([0, 0]));
        if still(left) || still(above) {
            return [0; 2];
        }
        self.whole()
    }

    /// The prediction of a whole macroblock's vector.
    pub(crate) fn whole(&self) -> Vector {
        self.predict(Split::Whole, 0, &[Motion::Absent; 4])
    }

    /// Whether any neighbour a whole macroblock's vector is predicted from uses the list: that
    /// is, with one reference picture, whether direct prediction does (8-184 to 8-186).
    fn used(&self) -> bool {
        let ([a, _], [b, _]) = (self.left, self.above);
        let c = match self.above_right {
            Motion::Absent => self.above_left,
            c => c,
        };
        [a, b, c].iter().any(|m| matches!(m, Motion::Moves(_)))
    }
}

/// The spatial direct prediction of a macroblock (8.4.1.2.2) from what each list has around it:
/// the lists used, and by list the vector of each 8x8 block. `still` has a bit for each block
/// whose co-located one in the picture after stands still (`colZeroFlag`).
pub(crate) fn direct(around: &[Around; 2], still: u8) -> (Lists, [[Vector; 4]; 2]) {
    let [past, ahead] = around.each_ref().map(Around::used);
    let lists = u8::from(past) | u8::from(ahead) << 1;
    if lists == 0 {
        return (BOTH, [[[0; 2]; 4]; 2]);
    }
    let vectors = |around: &Around| {
        let mv = if around.used() {
            around.whole()
        } else {
            [0; 2]
        };
        std::array::from_fn(|b| if still >> b & 1 == 1 { [0; 2] } else { mv })
    };
    (lists, around.each_ref().map(vectors))
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: fn(i16, i16) -> Motion = |x, y| Motion::Moves([x, y]);

    #[test]
    fn a_lone_neighbour_is_taken_whole() {
        let mut a = Around {
            left: [M(8, 4); 2],
            ..Around::default()
        };
        assert_eq!(a.whole(), [8, 4]);
        a.above = [Motion::Without; 2];
        assert_eq!(a.whole(), [8, 4]);
        a.above_right = M(-4, 12);
        // Two move: the median, with zero for the third.
        assert_eq!(a.whole(), [0, 4]);
    }

    #[test]
    fn halves_take_the_side_they_lie_on() {
        let a = Around {
            left: [M(1, 1), M(2, 2)],
            above: [M(3, 3), M(4, 4)],
            above_right: M(5, 5),
            above_left: M(6, 6),
        };
        let own = [M(7, 7), M(8, 8), M(9, 9), Motion::Absent];
        let of = |kind, first| a.predict(kind, first, &own)[0];
        assert_eq!([of(Split::Rows, 0), of(Split::Rows, 2)], [3, 2]);
        assert_eq!([of(Split::Columns, 0), of(Split::Columns, 1)], [1, 5]);
        assert_eq!(of(Split::Whole, 0), 3);
        // Medians of (1, 3, 4), (7, 4, 5), (2, 7, 8) and (9, 8, 7).
        assert_eq!([0, 1, 2, 3].map(|b| of(Split::Quarters, b)), [3, 5, 7, 8]);
        assert_eq!(a.skip(), [3, 3]);
    }

    #[test]
    fn skip_stands_still_beside_the_edge_or_a_still_block() {
        let mut a = Around {
            left: [M(4, 4); 2],
            above: [M(4, 4); 2],
            above_right: M(4, 4),
            above_left: M(4, 4),
        };
        assert_eq!(a.skip(), [4, 4]);
        a.left = [M(0, 0); 2];
        assert_eq!(a.skip(), [0, 0]);
        a.left = [Motion::Absent; 2];
        assert_eq!(a.skip(), [0, 0]);
        // An intra neighbour doesn't stand still, but moves nowhere in the median.
        a.left = [Motion::Without; 2];
        assert_eq!(a.skip(), [4, 4]);
    }

    #[test]
    fn direct_takes_the_lists_around_it_and_stands_where_the_next_picture_does() {
        let none = Around {
            left: [Motion::Without; 2],
            ..Around::default()
        };
        assert_eq!(direct(&[none; 2], 0), (BOTH, [[[0; 2]; 4]; 2]));
        let past = Around {
            above_left: M(6, -9),
            ..none
        };
        let moved = [6, -9];
        assert_eq!(
            direct(&[past, none], 0b0100),
            (1, [[moved, moved, [0; 2], moved], [[0; 2]; 4]])
        );
        // The block above and right hides the one above and left.
        let hidden = Around {
            above_right: Motion::Without,
            ..past
        };
        assert_eq!(direct(&[hidden, past], 0), (2, [[[0; 2]; 4], [moved; 4]]));
    }
}
