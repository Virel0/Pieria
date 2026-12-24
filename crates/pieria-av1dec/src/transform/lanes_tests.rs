use std::cell::Cell;

use pieria_core::Limits;

use super::steps::{Held, Kind, Lanes, inverse};
use super::*;
use crate::craft::Rng;

/// Every size and type of transform there is, run on coefficients of every magnitude and
/// spread: `add_inverse` itself holds each result to the specification's steps in tests.
#[test]
fn every_transform_gives_what_the_specifications_steps_do() {
    let mut rng = Rng::new(7);
    let mut mids = vec![0; 64 * 32];
    let mut coefs = Coefs::new();
    let (mut narrow, mut wide) = (0, 0);
    for round in 0..40 {
        for tx_size in 0..19 {
            let (w, h) = (1 << tx_width_log2(tx_size), 1 << tx_height_log2(tx_size));
            let largest: usize = w.max(h);
            for tx_type in 0..16 {
                let [row, col] = kinds(tx_type);
                // 64 points have the DCT alone, 32 the identity too.
                let allowed = |kind| match kind {
                    Kind::Dct => true,
                    Kind::Adst => largest <= 16,
                    Kind::Identity => largest <= 32,
                };
                if !allowed(row) || !allowed(col) {
                    continue;
                }
                let bit_depth = if rng.one_in(2) { 8 } else { 10 };
                let limit = 1i64 << (7 + bit_depth);
                let count = [1, 2, 6, 40, w * h][rng.below(5) as usize];
                let (rows, cols) = (1 + rng.below(32), 1 + rng.below(32));
                let magnitude = 1 << rng.below(9 + u64::from(bit_depth));
                for _ in 0..count {
                    let row = rng.below(rows.min(h as u64)) as usize;
                    let col = rng.below(cols.min(w as u64)) as usize;
                    let value = match rng.below(20) {
                        0 => -limit,
                        1 => limit - 1,
                        _ => rng.below(2 * magnitude) as i64 - magnitude as i64,
                    };
                    let value = if round < 20 { value / 16 } else { value };
                    coefs.set(row, col, value.clamp(-limit, limit - 1) as i32);
                }
                let tr = Transform {
                    tx_size,
                    tx_type,
                    lossless: tx_size == 0 && tx_type == 0 && rng.one_in(2),
                    bit_depth,
                };
                if coefs.sum < 4_000 {
                    narrow += 1;
                } else {
                    wide += 1;
                }
                let grey = 1 << (bit_depth - 1);
                let mut to = Plane::new(64, 64, grey, &Limits::default()).unwrap();
                add_inverse(&tr, &mut coefs, &mut to, [0, 0], &mut mids);
                assert!(coefs.values.iter().all(|&v| v == 0));
            }
        }
    }
    assert!(narrow > 1000 && wide > 1000, "{narrow} {wide}");
}

/// What a value of the working array is made of: how much of each input, and how far
/// rounding may have moved it.
#[derive(Debug, Clone, Copy)]
struct Reach {
    parts: [f64; 64],
    rounding: f64,
}

impl Default for Reach {
    fn default() -> Self {
        Self {
            parts: [0.0; 64],
            rounding: 0.0,
        }
    }
}

thread_local! {
    /// The largest part of an input a value had, and the most rounding.
    static MOST: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
}

impl Reach {
    /// `a * by + b * times`, as a step stores it, with `rounding` more.
    fn sum(a: Self, by: f64, b: Self, times: f64, rounding: f64) -> Self {
        let mut to = Self::default();
        for (to, (a, b)) in to.parts.iter_mut().zip(a.parts.iter().zip(&b.parts)) {
            *to = a * by + b * times;
        }
        to.rounding = a.rounding * by.abs() + b.rounding * times.abs() + rounding;
        let part = to.parts.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        MOST.with(|m| m.set((m.get().0.max(part), m.get().1.max(to.rounding))));
        to
    }
}

impl Lanes for Reach {
    type Has = ();
    const COUNT: usize = 1;

    fn from_coefs((): (), _: &[i32]) -> Self {
        Self::default()
    }

    fn from_mids((): (), _: &[i16]) -> Self {
        Self::default()
    }

    fn rotated(self, other: Self, cos: i32, sin: i32) -> (Self, Self) {
        let (cos, sin) = (f64::from(cos) / 4096.0, f64::from(sin) / 4096.0);
        (
            Self::sum(self, cos, other, -sin, 0.5),
            Self::sum(self, sin, other, cos, 0.5),
        )
    }

    fn scaled(self, by: i32) -> Self {
        Self::sum(self, f64::from(by) / 4096.0, self, 0.0, 0.5)
    }

    fn sum_difference(self, other: Self, _: Held) -> (Self, Self) {
        (
            Self::sum(self, 1.0, other, 1.0, 0.0),
            Self::sum(self, 1.0, other, -1.0, 0.0),
        )
    }

    fn negated(self) -> Self {
        Self::sum(self, -1.0, self, 0.0, 0.0)
    }

    fn shifted(self, by: u32) -> Self {
        Self::sum(self, f64::from(1 << by), self, 0.0, 0.0)
    }

    fn adst4([a, b, c, d]: [Self; 4]) -> [Self; 4] {
        let of = |by: [i32; 4]| {
            let [w, x, y, z] = by.map(|v| f64::from(v) / 4096.0);
            Self::sum(
                Self::sum(a, w, b, x, 0.0),
                1.0,
                Self::sum(c, y, d, z, 0.0),
                1.0,
                0.5,
            )
        };
        [
            of([1321, 3344, 3803, 2482]),
            of([2482, 3344, -1321, -3803]),
            of([3344, 0, -3344, 3344]),
            of([3803, -3344, 2482, -1321]),
        ]
    }

    fn put_mids(_: &[Self], _: bool, _: u32, _: &mut [i16], _: usize) {}

    fn add_to<T: crate::plane::Sample>(self, _: &mut [T], _: u16) {}
}

#[test]
fn no_value_of_a_narrow_block_can_grow_past_what_is_allowed_for() {
    for (kind, sizes) in [
        (Kind::Dct, 2..7),
        (Kind::Adst, 2..5),
        (Kind::Identity, 2..6),
    ] {
        for n in sizes {
            for end in [1usize << n, 1 << (n - 1)] {
                let mut t = [Reach::default(); 64];
                for (i, t) in t.iter_mut().enumerate().take(end.min(32)) {
                    t.parts[i] = 1.0;
                }
                MOST.with(|m| m.set((1.0, 0.0)));
                inverse(kind, n, end.min(32), &mut t, Held::to(16));
                let (part, rounding) = MOST.with(Cell::get);
                let allowed = f64::from(gain(kind, n)) / 16.0;
                assert!(part <= allowed, "{kind:?} {n}: {part} of an input");
                assert!(rounding < f64::from(ROUNDING), "{kind:?} {n}: {rounding}");
            }
        }
    }
}

/// Blocks whose coefficients sum to the most that lanes of 16 bits take, all in one place or
/// spread with the signs of a line of the transform, against lanes of 32 bits: these hold
/// every value the others might not.
#[test]
fn blocks_at_the_limit_of_narrow_lanes_are_those_of_wide_ones() {
    let mut rng = Rng::new(11);
    let grey = Plane::new(64, 64, 512, &Limits::default()).unwrap();
    let mut near = 0;
    for (tx_size, tx_type) in (0..19).flat_map(|size| (0..16).map(move |kind| (size, kind))) {
        if !exists(tx_size, tx_type) {
            continue;
        }
        let tr = Transform {
            tx_size,
            tx_type,
            lossless: false,
            bit_depth: 10,
        };
        let passes = Passes::of(&tr);
        let (w, h) = (
            (1usize << passes.log2_w).min(32),
            (1usize << passes.log2_h).min(32),
        );
        for round in 0..24 {
            let (rows, cols) = match round % 4 {
                0 => (1, 1),
                1 => (1, w),
                2 => (h, 1),
                _ => (h, w),
            };
            // The last row and column always, as they say how many there are.
            let (row, col) = (rng.below(h as u64) as usize, rng.below(w as u64) as usize);
            let (rows, cols) = (rows.max(row + 1), cols.max(col + 1));
            let most = (0..32_000).rev().find(|&sum| passes.is_narrow(sum, rows));
            let most = most.unwrap();
            let places: Vec<_> = match round % 4 {
                0 => vec![(row, col)],
                1 => (0..cols).map(|col| (row, col)).collect(),
                2 => (0..rows).map(|row| (row, col)).collect(),
                _ => (0..rows).map(|i| (i, i * 7 % cols)).collect(),
            };
            let each = (most / places.len() as u32) as i32;
            let (line, odd) = (rng.below(64) as f64, rng.below(2) == 0);
            let mut coefs = Coefs::new();
            for &(row, col) in &places {
                let k = if places.len() > 1 { row.max(col) } else { 0 } as f64;
                let angle = (2.0 * line + 1.0) * (k + f64::from(u8::from(odd)) / 2.0);
                let sign = (angle * std::f64::consts::PI / 128.0).cos() < 0.0;
                coefs.set(row, col, if sign { -each } else { each });
            }
            assert!(passes.is_narrow(coefs.sum, coefs.rows));
            near += usize::from(coefs.sum + 64 > most);
            let [narrow, narrow_twin] = with_twin(&tr, &coefs, &grey, true).unwrap();
            let [wide, wide_twin] = with_twin(&tr, &coefs, &grey, false).unwrap();
            assert!(narrow_twin == wide_twin, "{tr:?} {coefs:?}");
            assert!(narrow == wide && wide == wide_twin, "{tr:?} {coefs:?}");
        }
    }
    assert!(near > 1000, "{near}");
}
