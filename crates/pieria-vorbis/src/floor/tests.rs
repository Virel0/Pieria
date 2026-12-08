use super::*;
use crate::testing::Writer;

#[test]
#[allow(
    clippy::excessive_precision,
    reason = "the values as the specification prints them"
)]
fn the_decibel_table_has_the_specifications_values() {
    // Entries of Vorbis I's table 10.1, as printed.
    let printed = [
        (0, 1.064_986_3e-7),
        (1, 1.134_195_1e-7),
        (2, 1.207_901_5e-7),
        (63, 5.623_416e-6),
        (64, 5.988_857_2e-6),
        (127, 0.000_316_227_87),
        (128, 0.000_336_778_14),
        (191, 0.017_782_797),
        (200, 0.031_339_626),
        (253, 0.881_683_07),
        (254, 0.938_979_8),
        (255, 1.0),
    ];
    let table = db_table();
    for (i, value) in printed {
        assert_eq!(table[i], value, "entry {i}");
    }
}

#[test]
fn render_line_steps_as_bresenham_does() {
    // From (0, 0) to (10, 25): steps of 2 or 3, the error carried; the table here is the index.
    let mut db = [0f32; 256];
    for (i, v) in db.iter_mut().enumerate() {
        *v = i as f32;
    }
    let mut v = vec![1.0f32; 12];
    render_line(0, 0, 10, 25, &mut v, &db);
    assert_eq!(
        &v[..10],
        [0.0, 2.0, 5.0, 7.0, 10.0, 12.0, 15.0, 17.0, 20.0, 22.0]
    );
    assert_eq!(&v[10..], [1.0, 1.0], "past x1 is left alone");
    // Falling, by a fraction.
    let mut v = vec![1.0f32; 4];
    render_line(0, 10, 4, 7, &mut v, &db);
    assert_eq!(v, [10.0, 10.0, 9.0, 8.0]);
}

#[test]
fn render_line_in_four_runs_matches_one_walk() {
    // The specification's loop, one point after another, against the four runs, on lines long
    // and short, rising and falling, whose ends wrap the table, clipped and not.
    fn walk(x0: i32, y0: i32, x1: i32, y1: i32, v: &mut [f32], db: &[f32; 256]) {
        let (dy, adx) = (y1 - y0, x1 - x0);
        let base = dy / adx;
        let sy = if dy < 0 { base - 1 } else { base + 1 };
        let ady = dy.abs() - base.abs() * adx;
        let (mut y, mut err) = (y0, 0);
        for x in x0..x1.min(v.len() as i32) {
            if x > x0 {
                err += ady;
                if err >= adx {
                    err -= adx;
                    y += sy;
                } else {
                    y += base;
                }
            }
            v[x as usize] *= db[(y & 0xFF) as usize];
        }
    }
    let mut db = [0f32; 256];
    for (i, v) in db.iter_mut().enumerate() {
        *v = i as f32 + 0.5;
    }
    let mut seed = 1u32;
    let mut next = |m: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % m
    };
    for _ in 0..3000 {
        let x0 = next(300) as i32;
        let x1 = x0 + 1 + next(1200) as i32;
        let (y0, y1) = (next(300) as i32, next(300) as i32);
        let len = 1 + next(1600) as usize;
        let fill: Vec<f32> = (0..len).map(|i| 1.0 + (i % 7) as f32).collect();
        let (mut want, mut got) = (fill.clone(), fill);
        walk(x0, y0, x1, y1, &mut want, &db);
        render_line(x0, y0, x1, y1, &mut got, &db);
        assert_eq!(got, want, "({x0}, {y0}) to ({x1}, {y1}) in {len}");
    }
}

#[test]
fn render_point_rounds_towards_the_start() {
    assert_eq!(render_point(0, 10, 10, 20, 5), 15);
    assert_eq!(render_point(0, 10, 3, 20, 1), 13);
    assert_eq!(render_point(0, 20, 3, 10, 1), 17);
}

#[test]
fn neighbours_are_the_nearest_earlier_points() {
    let xs = [0, 128, 64, 32, 96, 16];
    assert_eq!(neighbours(&xs, 2), (0, 1));
    assert_eq!(neighbours(&xs, 3), (0, 2));
    assert_eq!(neighbours(&xs, 4), (2, 1));
    assert_eq!(neighbours(&xs, 5), (0, 3));
}

/// A floor 1 of one partition of class 0, two points at 32 and 96 (range bits 7), multiplier
/// 2, coded with the single book 0 (scalar, entries 0 to 127).
fn floor() -> (Floor1, Vec<Codebook>) {
    let mut w = Writer::default();
    w.codebook(1, &[7; 128]).put(4, 0);
    let mut b = Bits::new(&w.bytes);
    let books = vec![Codebook::read(&mut b, &pieria_core::Limits::default()).unwrap()];
    let mut w = Writer::default();
    w.put(5, 1).put(4, 0);
    // Class 0: 2 dimensions, no subclasses, its book 0 written as 1.
    w.put(3, 1).put(2, 0).put(8, 1);
    w.put(2, 1).put(4, 7).put(7, 32).put(7, 96);
    let f = Floor1::read(&mut Bits::new(&w.bytes), &books).unwrap();
    (f, books)
}

#[test]
fn a_floor_1_decodes_and_draws_its_curve() {
    let (f, books) = floor();
    // Nonzero, Y0 = 40, Y1 = 60 in 7 bits (range 128), then Y at 32 and 96 coded as entries.
    let mut w = Writer::default();
    w.put(1, 1).put(7, 40).put(7, 60).code(7, 0).code(7, 4);
    let mut ys = Vec::new();
    assert_eq!(
        f.decode(&mut Bits::new(&w.bytes), &books, &mut ys),
        Decoded::Used
    );
    assert_eq!(ys, [40, 60, 0, 4]);
    // The point at 32 is left on the line (predicted 45); at 96, predicted 55, 4 is even and
    // below the room, so 55 + 2 = 57. The curve runs 80 → 114 (at 96) → 120, times 2.
    let mut db = [0f32; 256];
    for (i, v) in db.iter_mut().enumerate() {
        *v = i as f32;
    }
    let mut spectrum = vec![1.0f32; 128];
    f.apply(&ys, &mut spectrum, &db);
    assert_eq!(
        (spectrum[0], spectrum[96], spectrum[127]),
        (80.0, 114.0, 119.0)
    );
    // Not nonzero: unused; the packet ending: every channel silent.
    let mut w = Writer::default();
    w.put(1, 0);
    assert_eq!(
        f.decode(&mut Bits::new(&w.bytes), &books, &mut ys),
        Decoded::Unused
    );
    assert_eq!(
        f.decode(&mut Bits::new(&[]), &books, &mut ys),
        Decoded::Ended
    );
    assert_eq!(
        f.decode(&mut Bits::new(&[0x51]), &books, &mut ys),
        Decoded::Ended
    );
}

#[test]
fn refuses_two_points_in_one_place() {
    let mut w = Writer::default();
    w.codebook(1, &[7; 128]).put(4, 0);
    let books =
        vec![Codebook::read(&mut Bits::new(&w.bytes), &pieria_core::Limits::default()).unwrap()];
    let mut w = Writer::default();
    w.put(5, 1).put(4, 0).put(3, 1).put(2, 0).put(8, 1);
    w.put(2, 1).put(4, 7).put(7, 32).put(7, 32);
    assert!(Floor1::read(&mut Bits::new(&w.bytes), &books).is_err());
}
