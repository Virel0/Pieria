use super::super::lines;
use super::*;
use crate::simd::{self, Job};

/// Samples that are flat, steep or noisy by turns, from `seed`.
fn samples(seed: &mut u64, bit_depth: u32) -> [[i16; LINES]; 16] {
    let mut next = || {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 33) as i32
    };
    let max = (1 << bit_depth) - 1;
    let mut v = [[0; LINES]; 16];
    for line in 0..LINES {
        let base = next() & max;
        let spread = [0, 1, 2, 6, 40, max][(next() % 6) as usize] << (bit_depth - 8).min(2);
        let step = [0, 0, 3, 30][(next() % 4) as usize];
        for (k, lane) in v.iter_mut().enumerate() {
            let noise = if spread > 0 {
                next() % (spread + 1) - spread / 2
            } else {
                0
            };
            let edge = if k >= 8 { step } else { 0 };
            lane[line] = (base + noise + edge).clamp(0, max) as i16;
        }
    }
    v
}

/// Filters lanes of whichever kind runs it.
struct Filter<'a> {
    v: &'a mut [[i16; LINES]; 16],
    size: u8,
    k: Strength,
}

impl Job for Filter<'_> {
    fn run<V: Lanes>(self, has: V::Has) {
        let mut lanes = self
            .v
            .map(|lane| V::from_words(has, &lane.map(|s| s as u16)));
        filter(has, &mut lanes, self.size, self.k);
        *self.v = lanes.map(|lane| lane.words().map(|s| s as i16));
    }
}

#[test]
fn eight_lines_at_once_are_the_lines_one_by_one() {
    let mut seed = 0x1234_5678_9ABC_DEF1;
    let mut used = [0usize; 4];
    // Under the interpreter a few rounds: it checks the memory the code touches, not the
    // arithmetic, which the full run checks.
    for round in 0..if cfg!(miri) { 24 } else { 6000 } {
        let bit_depth = [8, 10, 12][round % 3];
        let lvl = (round * 7 % 64) as i32;
        let k = Strength {
            limit: (lvl >> (round % 3)).clamp(1, 9),
            blimit: 2 * (lvl + 2) + 1,
            thresh: lvl >> 4,
            bit_depth,
        };
        let size = (round % 3) as u8;
        let v = samples(&mut seed, bit_depth);
        let (mut vector, mut plain) = (v, v);
        simd::run(Filter {
            v: &mut vector,
            size,
            k,
        });
        simd::twin(Filter {
            v: &mut plain,
            size,
            k,
        });
        assert_eq!(vector, plain, "round {round}, size {size}");
        for line in 0..LINES {
            let mut one: [i32; 16] = std::array::from_fn(|i| i32::from(v[i][line]));
            used[[0, 0, 1, 2, 0, 0, 0, 3][lines::filter(&mut one, size, k)]] += 1;
            let got: [i32; 16] = std::array::from_fn(|i| i32::from(plain[i][line]));
            assert_eq!(got, one, "round {round}, line {line}, size {size}");
        }
    }
    // Lines left alone, and each of the three filters.
    assert!(cfg!(miri) || used.iter().all(|&n| n > 500), "{used:?}");
}

#[test]
fn rows_turn_into_columns() {
    struct Turn<'a>(&'a mut [[u16; 8]; 8]);
    impl Job for Turn<'_> {
        fn run<V: Lanes>(self, has: V::Has) {
            let rows = self.0.map(|row| V::from_words(has, &row));
            *self.0 = V::turned(rows).map(Lanes::words);
        }
    }
    let rows: [[u16; 8]; 8] = std::array::from_fn(|r| std::array::from_fn(|c| (r * 8 + c) as u16));
    let (mut vector, mut plain) = (rows, rows);
    simd::run(Turn(&mut vector));
    simd::twin(Turn(&mut plain));
    assert_eq!(vector, plain);
    assert_eq!(plain[3][5], rows[5][3]);
    // Bytes go in and out as they are.
    struct Bytes<'a>(&'a mut [u8; 8]);
    impl Job for Bytes<'_> {
        fn run<V: Lanes>(self, has: V::Has) {
            *self.0 = V::from_bytes(has, self.0).plus(V::splat(has, 1)).bytes();
        }
    }
    let mut bytes = [0, 1, 2, 100, 200, 253, 254, 9];
    simd::run(Bytes(&mut bytes));
    assert_eq!(bytes, [1, 2, 3, 101, 201, 254, 255, 10]);
}

/// Filters an edge of a plane of rows of 40 samples with lanes of whichever kind runs it.
struct InPlane<'a> {
    data: &'a mut [u16],
    along: bool,
    place: usize,
    reach: u8,
    k: Strength,
}

impl Job for InPlane<'_> {
    fn run<V: Lanes>(self, has: V::Has) {
        let (plane, place, k) = ((self.data, 40), self.place, self.k);
        match (self.along, self.reach) {
            (true, 1) => along::<V, 1>(has, plane, place, k),
            (true, 2) => along::<V, 2>(has, plane, place, k),
            (true, _) => along::<V, 3>(has, plane, place, k),
            (false, 1) => beside::<V, 1>(has, plane, place, k),
            (false, 2) => beside::<V, 2>(has, plane, place, k),
            (false, _) => beside::<V, 3>(has, plane, place, k),
        }
    }
}

#[test]
fn an_edge_of_a_plane_is_filtered_where_it_lies() {
    let mut seed = 0x0FED_CBA9_8765_4321;
    let mut changed = 0;
    for round in 0..if cfg!(miri) { 12 } else { 1200 } {
        let bit_depth = [10, 12][round % 2];
        let (reach, down) = ((round / 2 % 3) as u8 + 1, round / 6 % 2 == 0);
        let k = Strength {
            limit: 9,
            blimit: 90,
            thresh: 2,
            bit_depth,
        };
        // The edge between the 16th and the 17th line of samples, across or down, eight lines
        // from the 10th on.
        let (across, next) = if down { (1, 40) } else { (40, 1) };
        let place = 16 * across + 10 * next;
        let mut data = vec![0u16; 40 * 40];
        for (i, slot) in data.iter_mut().enumerate() {
            *slot = (i % 7) as u16;
        }
        let v = samples(&mut seed, bit_depth);
        for (i, lane) in v.iter().enumerate() {
            for (line, &sample) in lane.iter().enumerate() {
                data[place + line * next + i * across - 8 * across] = sample as u16;
            }
        }
        let (mut vector, mut plain, mut worded) = (data.clone(), data.clone(), data.clone());
        for line in 0..LINES {
            let at = |i: usize| place + line * next + i * across - 8 * across;
            let mut one: [i32; 16] = std::array::from_fn(|i| i32::from(worded[at(i)]));
            lines::filter(&mut one, reach - 1, k);
            for (i, &sample) in one.iter().enumerate() {
                worded[at(i)] = sample as u16;
            }
        }
        let along = !down;
        simd::run(InPlane {
            data: &mut vector,
            along,
            place,
            reach,
            k,
        });
        simd::twin(InPlane {
            data: &mut plain,
            along,
            place,
            reach,
            k,
        });
        assert_eq!(vector, plain, "round {round}");
        assert_eq!(plain, worded, "round {round}");
        changed += usize::from(worded != data);
        // An edge too near the plane's start for its samples is left alone.
        let mut short = data.clone();
        simd::run(InPlane {
            data: &mut short,
            along,
            place: 3 * across,
            reach,
            k,
        });
        assert_eq!(short, data, "round {round}");
    }
    assert!(cfg!(miri) || changed > 600, "{changed}");
}
