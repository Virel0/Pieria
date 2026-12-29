//! Where to start searching for vectors: along the look ahead's, picture by picture, from a
//! picture to the ones it is predicted from. Those are up to four pictures away, which in fast
//! motion is further than a search finds its way from a neighbour's vector.

use crate::cu::Mv;
use crate::look::Look;

/// A block of the look ahead's, in samples.
const SIDE: i32 = 16;

/// Where the blocks of 16x16 of each picture of a run are found in the one before it, in samples.
#[derive(Debug, Default)]
pub(crate) struct Moves {
    fields: Vec<Vec<[i16; 2]>>,
    /// How many blocks each has across and down.
    size: (usize, usize),
}

impl Moves {
    /// Of `looks`, pictures one after the other, the first of them after one coded.
    pub(crate) fn new<'l>(looks: impl Iterator<Item = &'l Look>) -> Self {
        let mut size = (0, 0);
        let field = |look: &Look| {
            size = look.size();
            (0..look.blocks()).map(|at| look.moved(at).0).collect()
        };
        Self {
            fields: looks.map(field).collect(),
            size,
        }
    }

    /// For each block of 16x16 of picture `of`, counted from 1, line by line, its vector into
    /// picture `to`, 0 being the one coded before them.
    pub(crate) fn between(&self, of: usize, to: usize) -> Vec<Mv> {
        let (columns, rows) = self.size;
        // A picture's field leads to the one before it. To a later one it is that one's, back.
        let back: Vec<_> = self.fields.get(to..of).unwrap_or_default().iter().collect();
        let forth: Vec<_> = self.fields.get(of..to).unwrap_or_default().iter().collect();
        let steps = back.iter().rev().map(|f| (*f, 1));
        let steps: Vec<_> = steps.chain(forth.iter().map(|f| (*f, -1))).collect();
        let nearest = |v: i32, count: usize| {
            ((v + SIDE / 2) / SIDE).clamp(0, (count as i32 - 1).max(0)) as usize
        };
        let from = |at: usize| {
            let own = [at % columns.max(1), at / columns.max(1)].map(|n| SIDE * n as i32);
            let place = steps.iter().fold(own, |place, (field, way)| {
                let at = nearest(place[1], rows) * columns + nearest(place[0], columns);
                let [x, y] = field.get(at).copied().unwrap_or_default().map(i32::from);
                [place[0] + way * x, place[1] + way * y]
            });
            [0, 1].map(|c: usize| {
                let moved = place
                    .get(c)
                    .zip(own.get(c))
                    .map_or(0, |(to, from)| to - from);
                (4 * moved).clamp(-32768, 32767) as i16
            })
        };
        (0..columns * rows).map(from).collect()
    }
}

#[cfg(test)]
mod tests {
    use pieria_core::Limits;

    use super::*;
    use crate::params::Shape;
    use crate::plane::Source;

    /// The look ahead of four pictures after one, of a pattern that goes 14 samples to the right
    /// and 6 up from each to the next.
    fn pan() -> Vec<Look> {
        let shape = Shape::new([256, 192], 8, [25, 1], 3, &Limits::default()).unwrap();
        let mut all: Vec<Look> = Vec::new();
        for n in 0..5 {
            let of = |x: i32, y: i32| {
                let (x, y) = (f64::from(x - 14 * n), f64::from(y + 6 * n));
                let waves = (x / 9.0).sin() + (y / 7.0).cos() + ((x + 2.0 * y) / 23.0).sin();
                (128.0 + 40.0 * waves) as u8
            };
            let y: Vec<u8> = (0..192)
                .flat_map(|y| (0..256).map(move |x| of(x, y)))
                .collect();
            let source = Source::<u8>::new(&shape, &y, &[128; 256 * 96]);
            let before = all.last().map(|look| &*look.half);
            all.push(Look::new(&source, 8, before, true));
        }
        all.split_off(1)
    }

    #[test]
    fn a_pan_is_followed_over_pictures_both_ways() {
        let looks = pan();
        let moves = Moves::new(looks.iter());
        for (of, to) in [(4, 0), (2, 0), (2, 4), (1, 0), (1, 2), (3, 2), (3, 4)] {
            let vectors = moves.between(of, to);
            assert_eq!(vectors.len(), 16 * 12);
            let steps = of as i16 - to as i16;
            let right = [-4 * 14 * steps, 4 * 6 * steps];
            // Where no block on the way leaves the picture, and a sample a picture off at most.
            let mut near = 0;
            for y in 3..9 {
                for x in 5..11 {
                    let [a, b] = vectors[y * 16 + x];
                    let most = 4 * steps.unsigned_abs();
                    let off = [a.abs_diff(right[0]), b.abs_diff(right[1])];
                    near += usize::from(off[0] <= most && off[1] <= most);
                }
            }
            assert!(near >= 32, "{of} to {to}: {near} of 36");
        }
    }

    #[test]
    fn nothing_known_is_no_start() {
        assert!(Moves::default().between(4, 0).is_empty());
        let looks = pan();
        let still = Moves::new(looks.iter()).between(3, 3);
        assert!(still.iter().all(|&mv| mv == [0; 2]));
    }
}
