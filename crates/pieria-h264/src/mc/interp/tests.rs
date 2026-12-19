use super::*;

/// Marsaglia's xorshift.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// A plane's sample at (x, y), each coordinate moved to the plane's nearest edge (8-239).
fn at(plane: &[u8], (pw, ph): (usize, usize), x: isize, y: isize) -> i32 {
    let x = x.clamp(0, pw as isize - 1) as usize;
    let y = y.clamp(0, ph as isize - 1) as usize;
    i32::from(plane[y * pw + x])
}

/// The luma sample at quarter-sample position (`4 * x + fx`, `4 * y + fy`), sample by sample
/// from 8.4.2.2.1 and table 8-12: the model the row filters must match.
fn model_luma(plane: &[u8], size: (usize, usize), x: isize, y: isize, (fx, fy): (i32, i32)) -> u8 {
    let g = |dx: isize, dy: isize| at(plane, size, x + dx, y + dy);
    let tap = |v: [i32; 6]| v[0] - 5 * v[1] + 20 * v[2] + 20 * v[3] - 5 * v[4] + v[5];
    let b1 = |dx: isize, dy: isize| tap(std::array::from_fn(|k| g(dx + k as isize - 2, dy)));
    let h1 = |dx: isize, dy: isize| tap(std::array::from_fn(|k| g(dx, dy + k as isize - 2)));
    let clip = |v: i32| v.clamp(0, 255);
    let b = |dx, dy| clip((b1(dx, dy) + 16) >> 5);
    let h = |dx, dy| clip((h1(dx, dy) + 16) >> 5);
    let j = clip((tap(std::array::from_fn(|k| b1(0, k as isize - 2))) + 512) >> 10);
    let avg = |a: i32, b: i32| (a + b + 1) >> 1;
    let v = match (fx, fy) {
        (0, 0) => g(0, 0),
        (1, 0) => avg(g(0, 0), b(0, 0)),
        (2, 0) => b(0, 0),
        (3, 0) => avg(g(1, 0), b(0, 0)),
        (0, 1) => avg(g(0, 0), h(0, 0)),
        (0, 2) => h(0, 0),
        (0, 3) => avg(g(0, 1), h(0, 0)),
        (2, 2) => j,
        (2, 1) => avg(b(0, 0), j),
        (2, 3) => avg(b(0, 1), j),
        (1, 2) => avg(h(0, 0), j),
        (3, 2) => avg(h(1, 0), j),
        (1, 1) => avg(b(0, 0), h(0, 0)),
        (3, 1) => avg(b(0, 0), h(1, 0)),
        (1, 3) => avg(h(0, 0), b(0, 1)),
        _ => avg(h(1, 0), b(0, 1)),
    };
    v as u8
}

/// The chroma sample at eighth-sample position (`8 * x + fx`, `8 * y + fy`) (8-266).
fn model_chroma(
    plane: &[u8],
    size: (usize, usize),
    x: isize,
    y: isize,
    (fx, fy): (i32, i32),
) -> u8 {
    let s = |dx, dy| at(plane, size, x + dx, y + dy);
    (((8 - fx) * (8 - fy) * s(0, 0)
        + fx * (8 - fy) * s(1, 0)
        + (8 - fx) * fy * s(0, 1)
        + fx * fy * s(1, 1)
        + 32)
        >> 6) as u8
}

#[test]
fn luma_and_chroma_match_the_model_at_every_fraction() {
    let mut noise = Noise(0x1234_5678);
    for size in [(48, 32), (16, 16), (64, 48)] {
        let plane: Vec<u8> = (0..size.0 * size.1).map(|_| noise.next() as u8).collect();
        for _ in 0..3_000 {
            let (w, h) = [(16, 16), (16, 8), (8, 16), (8, 8), (8, 4), (4, 8), (4, 4)]
                [(noise.next() % 7) as usize];
            let x = (noise.next() as usize % (size.0 / 4)) * 4;
            let y = (noise.next() as usize % (size.1 / 4)) * 4;
            // Vectors reaching well outside the plane on every side, at every fraction.
            let mv = [0, 1].map(|_| (noise.next() % 401) as i32 - 200);
            let mut out = [0u8; 256];
            luma(&plane, size, (x, y), mv, (w, h), &mut out);
            for yy in 0..h {
                for xx in 0..w {
                    let want = model_luma(
                        &plane,
                        size,
                        (x + xx) as isize + (mv[0] >> 2) as isize,
                        (y + yy) as isize + (mv[1] >> 2) as isize,
                        (mv[0] & 3, mv[1] & 3),
                    );
                    assert_eq!(out[yy * PITCH + xx], want, "{w}x{h} at {x},{y} by {mv:?}");
                }
            }
            let csize = (size.0 / 2, size.1 / 2);
            let cplane = &plane[..csize.0 * csize.1];
            let mut out = [0u8; 64];
            let (cx, cy) = (x / 2, y / 2);
            chroma(cplane, csize, (cx, cy), mv, (w / 2, h / 2), &mut out);
            for yy in 0..h / 2 {
                for xx in 0..w / 2 {
                    let want = model_chroma(
                        cplane,
                        csize,
                        (cx + xx) as isize + (mv[0] >> 3) as isize,
                        (cy + yy) as isize + (mv[1] >> 3) as isize,
                        (mv[0] & 7, mv[1] & 7),
                    );
                    assert_eq!(
                        out[yy * 8 + xx],
                        want,
                        "chroma {w}x{h} at {x},{y} by {mv:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn whole_sample_blocks_are_the_same_from_a_plane_held_whole_and_line_by_line() {
    // A plane read as a frame and as each of its fields (every other line, from line 0 or 1),
    // with blocks inside it, on its edges and past them: the rows taken a stride at a time
    // from the whole plane are the lines' own samples, and where the block reaches past the
    // plane the copy is left to the window, either way.
    let (pw, lines) = (40usize, 36usize);
    let mut noise = Noise(0x1234_5678);
    let plane: Vec<u8> = (0..pw * lines).map(|_| noise.next() as u8).collect();
    for (first, step) in [(0usize, 1usize), (0, 2), (1, 2)] {
        let ph = lines / step;
        let line = |y: usize| {
            let at = (first + y * step) * pw;
            &plane[at..at + pw]
        };
        let whole = Whole {
            data: &plane,
            first: first * pw,
            stride: step * pw,
        };
        let mut inside = 0;
        for &(x, y) in &[(0isize, 0isize), (3, 5), (24, 2), (25, 1), (-1, 4), (8, -2)] {
            for &(bx, by) in &[(0isize, 0isize), (0, 1), (0, 2), (0, 3), (1, 0)] {
                let at = (x + bx, y + by * (ph as isize - 16) / 3);
                let (mut a, mut b) = ([1u8; 256], [2u8; 256]);
                let did =
                    whole_samples::<16, PITCH, 256>((&line, Some(whole)), (pw, ph), at, 16, &mut a);
                let plain =
                    whole_samples::<16, PITCH, 256>((&line, None), (pw, ph), at, 16, &mut b);
                assert_eq!(did, plain, "at {at:?} of field ({first}, {step})");
                let fits =
                    at.0 >= 0 && at.1 >= 0 && at.0 + 16 <= pw as isize && at.1 + 16 <= ph as isize;
                assert_eq!(did, fits, "at {at:?} of field ({first}, {step})");
                if !did {
                    continue;
                }
                inside += 1;
                assert_eq!(a, b, "at {at:?} of field ({first}, {step})");
                for r in 0..16 {
                    let y = at.1 as usize + r;
                    let x = at.0 as usize;
                    assert_eq!(a[r * 16..r * 16 + 16], line(y)[x..x + 16]);
                }
            }
        }
        assert!(inside >= 8, "{inside}");
        // Chroma's rows are 8 apart, and narrow blocks leave the rest of each row alone.
        let mut c = [7u8; 64];
        assert!(whole_samples::<4, 8, 64>(
            (&line, Some(whole)),
            (pw, ph),
            (5, 2),
            3,
            &mut c
        ));
        for r in 0..8 {
            let row = &c[r * 8..r * 8 + 8];
            if r < 3 {
                assert_eq!(row[..4], line(2 + r)[5..9]);
                assert_eq!(row[4..], [7; 4]);
            } else {
                assert_eq!(row, [7; 8]);
            }
        }
    }
    // A plane of which only the first lines are there yet doesn't give a block below them.
    let whole = Whole {
        data: &plane[..10 * pw],
        first: 0,
        stride: pw,
    };
    let line = |y: usize| {
        plane
            .get(y * pw..(y + 1) * pw)
            .filter(|_| y < 10)
            .unwrap_or_default()
    };
    let mut a = [0u8; 256];
    assert!(!whole_samples::<16, PITCH, 256>(
        (&line, Some(whole)),
        (pw, lines),
        (0, 0),
        16,
        &mut a
    ));
    assert!(whole_samples::<16, PITCH, 256>(
        (&line, Some(whole)),
        (pw, lines),
        (0, 0),
        8,
        &mut a
    ));
}

#[test]
fn a_blocks_rows_come_a_stride_apart_as_far_as_the_data_goes() {
    // A window of 5 rows 24 apart, each sample its row and column, cut after the last row's
    // 9th sample, as a block's reference samples are at a plane's end.
    let data: Vec<u8> = (0..4 * STRIDE + 9)
        .map(|i| (16 * (i / STRIDE) + i % STRIDE) as u8)
        .collect();
    let src = Src {
        data: &data,
        origin: 0,
        stride: STRIDE,
    };
    for (r, c) in [(0, 0), (1, 2), (3, 8)] {
        let mut lines = src.lines(r, c);
        for row in r..5 {
            let line = lines.row();
            // Every row starts at its sample and holds all the data after it.
            assert_eq!(line.len(), data.len() - (row * STRIDE + c), "row {row}");
            assert_eq!(line[0], (16 * row + c) as u8, "row {row}");
        }
        // Past the last row there is nothing, however often it is asked for.
        assert!(lines.row().is_empty() && lines.row().is_empty());
    }
    // The last row cut short of a column asked for: no rows at all from there.
    assert!(src.lines(4, 9).row().is_empty());
    assert!(src.lines(7, 0).row().is_empty());
    // A source that starts inside its data, as a block inside a reference plane does.
    let inner = Src {
        data: &data,
        origin: STRIDE + 3,
        stride: STRIDE,
    };
    let mut lines = inner.lines(1, 1);
    assert_eq!(lines.row()[..2], [36, 37]);
    assert_eq!(lines.row()[..2], [52, 53]);
}

#[test]
fn the_twins_filter_a_window_cut_after_its_last_sample() {
    // The twins alone, with no vector code: a window of any bytes, whole and cut after the
    // last sample an 8x8 block needs, gives the same samples, and leaves the rest of the
    // prediction as it was.
    let mut rng = Noise(0x2545_F491);
    let win: Vec<u8> = (0..ROWS * STRIDE).map(|_| rng.next() as u8).collect();
    let need = 12 * STRIDE + 13;
    let whole = Src {
        data: &win,
        origin: 0,
        stride: STRIDE,
    };
    let cut = Src {
        data: &win[..need],
        ..whole
    };
    let wh = (8, 8);
    let both = |f: &dyn Fn(Src<'_>, &mut [u8; 256])| {
        let (mut a, mut b) = ([7u8; 256], [7u8; 256]);
        f(whole, &mut a);
        f(cut, &mut b);
        assert_eq!(a, b);
        assert!(a.chunks(16).all(|row| row[8..] == [7; 8]));
        assert!(a[8 * 16..].iter().all(|&s| s == 7));
        a
    };
    let h = both(&|s, o| horizontal_twin(s, 2, wh, o));
    let v = both(&|s, o| vertical_twin(s, 2, wh, o));
    let j = both(&|s, o| centre_twin(s, wh, o));
    assert!(h != v && v != j);
    let (mut c, mut d) = ([7u8; 64], [7u8; 64]);
    chroma_twin(whole, [20, 12, 20, 12], (8, 8), &mut c);
    let cut = Src {
        data: &win[..8 * STRIDE + 9],
        ..whole
    };
    chroma_twin(cut, [20, 12, 20, 12], (8, 8), &mut d);
    assert_eq!(c, d);
}
