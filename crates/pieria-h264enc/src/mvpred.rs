//! Motion vector prediction (ITU-T H.264, 8.4.1.1 and 8.4.1.3) with one reference picture and
//! partitions of 8x8 blocks at least.

use crate::mb::{Kind, Vector};

/// A neighbouring block, as prediction sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Motion {
    /// Outside the picture, or not coded yet.
    #[default]
    Absent,
    Intra,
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
        (Motion::Moves(v), Motion::Absent | Motion::Intra, Motion::Absent | Motion::Intra)
        | (Motion::Absent | Motion::Intra, Motion::Moves(v), Motion::Absent | Motion::Intra)
        | (Motion::Absent | Motion::Intra, Motion::Absent | Motion::Intra, Motion::Moves(v)) => v,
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
    /// The prediction of the vector of the partition of a macroblock of `kind` whose first 8x8
    /// block is `first`, `own` being the vectors of the partitions before it.
    pub(crate) fn predict(&self, kind: Kind, first: usize, own: &[Vector; 4]) -> Vector {
        let [own0, own1, own2, _] = own.map(Motion::Moves);
        let ([left0, left1], [above0, above1]) = (self.left, self.above);
        let or = |c: Motion, d: Motion| if c == Motion::Absent { d } else { c };
        let right = or(self.above_right, above0);
        match (kind, first) {
            (Kind::P16x8, 0) => match above0 {
                Motion::Moves(v) => v,
                _ => general(left0, above0, or(self.above_right, self.above_left)),
            },
            (Kind::P16x8, _) => match left1 {
                Motion::Moves(v) => v,
                _ => general(left1, own0, left0),
            },
            (Kind::P8x16, 0) => match left0 {
                Motion::Moves(v) => v,
                _ => general(left0, above0, or(above1, self.above_left)),
            },
            (Kind::P8x16, _) => match right {
                Motion::Moves(v) => v,
                _ => general(own0, above1, right),
            },
            (Kind::P8x8, 0) => general(left0, above0, or(above1, self.above_left)),
            (Kind::P8x8, 1) => general(own0, above1, right),
            (Kind::P8x8, 2) => general(left1, own0, own1),
            (Kind::P8x8, _) => general(own2, own1, own0),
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
        self.predict(Kind::P16x16, 0, &[[0; 2]; 4])
    }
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
        assert_eq!(a.predict(Kind::P16x16, 0, &[[0; 2]; 4]), [8, 4]);
        a.above = [Motion::Intra; 2];
        assert_eq!(a.predict(Kind::P16x16, 0, &[[0; 2]; 4]), [8, 4]);
        a.above_right = M(-4, 12);
        // Two move: the median, with zero for the third.
        assert_eq!(a.predict(Kind::P16x16, 0, &[[0; 2]; 4]), [0, 4]);
    }

    #[test]
    fn halves_take_the_side_they_lie_on() {
        let a = Around {
            left: [M(1, 1), M(2, 2)],
            above: [M(3, 3), M(4, 4)],
            above_right: M(5, 5),
            above_left: M(6, 6),
        };
        let own = [[7, 7], [8, 8], [9, 9], [0, 0]];
        let of = |kind, first| a.predict(kind, first, &own)[0];
        assert_eq!([of(Kind::P16x8, 0), of(Kind::P16x8, 2)], [3, 2]);
        assert_eq!([of(Kind::P8x16, 0), of(Kind::P8x16, 1)], [1, 5]);
        assert_eq!(of(Kind::P16x16, 0), 3);
        // Medians of (1, 3, 4), (7, 4, 5), (2, 7, 8) and (9, 8, 7).
        assert_eq!([0, 1, 2, 3].map(|b| of(Kind::P8x8, b)), [3, 5, 7, 8]);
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
        a.left = [Motion::Intra; 2];
        assert_eq!(a.skip(), [4, 4]);
    }
}
