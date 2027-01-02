use super::*;
use crate::plane::strip_of;

/// Luma sample (`x`, `y`) at quarter place (`fx`, `fy`) by the clause's formulas (8.4.2.2.1).
fn model(s: &dyn Fn(isize, isize) -> i32, x: isize, y: isize, fx: i16, fy: i16) -> u8 {
    let clip = |v: i32| v.clamp(0, 255);
    let across = |x: isize, y: isize| {
        let p = |i: isize| s(x + i, y);
        taps(p(-2), p(-1), p(0), p(1), p(2), p(3))
    };
    let down = |x: isize, y: isize| {
        let p = |i: isize| s(x, y + i);
        taps(p(-2), p(-1), p(0), p(1), p(2), p(3))
    };
    let b = |x, y| clip((across(x, y) + 16) >> 5);
    let h = |x, y| clip((down(x, y) + 16) >> 5);
    let j = {
        let p = |i: isize| across(x, y + i);
        clip((taps(p(-2), p(-1), p(0), p(1), p(2), p(3)) + 512) >> 10)
    };
    let two = |a: i32, b: i32| (a + b + 1) >> 1;
    let (g, right, below) = (s(x, y), s(x + 1, y), s(x, y + 1));
    let v = match (fx, fy) {
        (0, 0) => g,
        (1, 0) => two(g, b(x, y)),
        (2, 0) => b(x, y),
        (3, 0) => two(b(x, y), right),
        (0, 1) => two(g, h(x, y)),
        (0, 2) => h(x, y),
        (0, 3) => two(h(x, y), below),
        (1, 1) => two(b(x, y), h(x, y)),
        (2, 1) => two(b(x, y), j),
        (3, 1) => two(b(x, y), h(x + 1, y)),
        (1, 2) => two(h(x, y), j),
        (2, 2) => j,
        (3, 2) => two(j, h(x + 1, y)),
        (1, 3) => two(h(x, y), b(x, y + 1)),
        (2, 3) => two(j, b(x, y + 1)),
        _ => two(h(x + 1, y), b(x, y + 1)),
    };
    v as u8
}

#[test]
fn predictions_are_the_clauses_formulas() {
    // Full-scale noise, which clips both ways, in a 48 × 48 picture.
    let sample = |x: isize, y: isize| -> i32 {
        let (x, y) = (x.clamp(0, 47) as u32, y.clamp(0, 47) as u32);
        let h = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(2_246_822_519);
        let v = (h ^ h >> 15).wrapping_mul(3_266_489_917) >> 24;
        (if v % 3 == 0 { v } else { 255 * (v % 2) }) as i32
    };
    let strips = [0, 1, 2].map(|row| {
        strip_of(3, row, |p, x, y| match p {
            0 => sample(x as isize, y) as u8,
            _ => sample(x as isize, y.clamp(0, 23)) as u8,
        })
    });
    let w = Window::new((-28, 76), 3, |row| strips.get(row));
    for (x, y) in [(16isize, 16isize), (-20, 3), (40, 38), (5, -16)] {
        let halves = Halves::new(&w, (x, y), (16, 16));
        for (dx, dy) in (-3..=3).flat_map(|a| (-3..=3).map(move |b| (a, b))) {
            let got: [[u8; 16]; 16] = halves.at((0, 0), [dx, dy]);
            let (ox, oy) = (x + isize::from(dx >> 2), y + isize::from(dy >> 2));
            for (r, c) in (0..16).flat_map(|r| (0..16).map(move |c| (r, c))) {
                let expected = model(&sample, ox + c as isize, oy + r as isize, dx & 3, dy & 3);
                assert_eq!(
                    got[r][c], expected,
                    "({x}, {y}) by ({dx}, {dy}) at ({c}, {r})"
                );
            }
            let part: [[u8; 8]; 8] = halves.at((8, 0), [dx, dy]);
            assert!(part.iter().zip(&got).all(|(p, g)| p[..] == g[8..]));
        }
    }
    let chroma_sample = |x: isize, y: isize| sample(x.clamp(0, 23), y.clamp(0, 23));
    for mv in [[0i16, 0], [5, 3], [-13, 22], [-7, -49], [63, 1]] {
        let got: [[u8; 8]; 8] = chroma(&w, 1, (8, 8), mv);
        let [mx, my] = mv.map(isize::from);
        let (fx, fy) = ((mx & 7) as i32, (my & 7) as i32);
        for (r, c) in (0..8).flat_map(|r| (0..8).map(move |c| (r, c))) {
            let (x, y) = (8 + c as isize + (mx >> 3), 8 + r as isize + (my >> 3));
            let s = |i, j| chroma_sample(x + i, y + j);
            let v = (8 - fx) * (8 - fy) * s(0, 0)
                + fx * (8 - fy) * s(1, 0)
                + (8 - fx) * fy * s(0, 1)
                + fx * fy * s(1, 1);
            assert_eq!(i32::from(got[r][c]), (v + 32) >> 6, "{mv:?} at ({c}, {r})");
        }
    }
}

#[test]
fn columns_are_made_as_they_are_wanted() {
    // Nothing yet: what is wanted.
    assert_eq!(missing((0, 0), (1, 17), 18), Some((1, 16)));
    assert_eq!(missing((0, 0), (2, 10), 10), Some((2, 8)));
    // Made already.
    assert_eq!(missing((1, 17), (1, 17), 18), None);
    assert_eq!(missing((0, 17), (9, 17), 18), None);
    // A column more on either side, and a partition's.
    assert_eq!(missing((1, 17), (0, 16), 18), Some((0, 8)));
    assert_eq!(missing((1, 17), (2, 18), 18), Some((10, 8)));
    assert_eq!(missing((0, 16), (10, 18), 18), Some((10, 8)));
    assert_eq!(missing((1, 9), (2, 10), 10), Some((2, 8)));
    // Further than eight away: the eight next to what is made, first.
    assert_eq!(missing((10, 18), (0, 8), 18), Some((2, 8)));
    assert_eq!(missing((0, 8), (2, 18), 18), Some((8, 8)));
    // Not columns of the plane.
    assert_eq!(missing((0, 0), (4, 20), 18), None);
    // Whatever is asked for in whatever order, it is made in the end, without a gap.
    for all in [10, 18] {
        let wide = [(0, 16), (1, 17), (2, 18)]
            .into_iter()
            .filter(|_| all == 18);
        let wanted: Vec<_> = [(0, 8), (1, 9), (2, 10), (all - 8, all), (all - 9, all - 1)]
            .into_iter()
            .chain(wide)
            .collect();
        for &(a, b) in &wanted {
            for &(c, d) in &wanted {
                let mut made = (0, 0);
                let mut columns = vec![false; all];
                for wanted in [(a, b), (c, d), (a, b)] {
                    while let Some((first, count)) = missing(made, wanted, all) {
                        columns[first..first + count].fill(true);
                        made = match made {
                            (0, 0) => (first, first + count),
                            (from, to) => (from.min(first), to.max(first + count)),
                        };
                        assert!(columns[made.0..made.1].iter().all(|&made| made));
                    }
                    assert!(
                        made.0 <= wanted.0 && wanted.1 <= made.1,
                        "{made:?} {wanted:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn planes_made_a_few_columns_at_a_time_are_the_whole_ones() {
    let sample = |x: usize, y: isize| {
        let (x, y) = (x as u32, y as u32);
        let h = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(2_246_822_519);
        ((h ^ h >> 15).wrapping_mul(3_266_489_917) >> 24) as u8
    };
    let strips = [0, 1, 2].map(|row| strip_of(3, row, |_, x, y| sample(x, y)));
    let w = Window::new((-28, 76), 3, |row| strips.get(row));
    let places = || (-3..=3).flat_map(|dx| (-3..=3).map(move |dy| [dx, dy]));
    // Each place asked for first, and after it all of them in two orders: every way a plane
    // grows from what the first asks for.
    for first in places() {
        for backwards in [false, true] {
            let halves = Halves::new(&w, (16, 16), (16, 16));
            let mut rest: Vec<_> = places().collect();
            if backwards {
                rest.reverse();
            }
            for [dx, dy] in [first].into_iter().chain(rest) {
                let at = (16 + isize::from(dx >> 2), 16 + isize::from(dy >> 2));
                let whole: [[u8; 16]; 16] = luma(&w, at, [dx & 3, dy & 3]);
                assert_eq!(halves.at((0, 0), [dx, dy]), whole, "{first:?} {dx} {dy}");
                let part: [[u8; 8]; 8] = luma(&w, (at.0 + 8, at.1 + 8), [dx & 3, dy & 3]);
                assert_eq!(halves.at((8, 8), [dx, dy]), part, "{first:?} {dx} {dy}");
            }
        }
    }
}
