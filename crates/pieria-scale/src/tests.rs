use super::taps::{Along, Grid, MOST, PAD, Taps};
use super::*;

mod deep;
mod shared;

/// Pictures of `input` made `output`, 8 bits narrow range with chroma beside the left luma sample.
fn settings(input: [u32; 2], output: [u32; 2]) -> Settings {
    Settings {
        input,
        output,
        depth: 8,
        full_range: false,
        siting: [[0.0, 0.5]; 2],
        filter: Filter::Bicubic,
        colour: Colour::Keep,
    }
}

fn samples([w, h]: [u32; 2]) -> usize {
    (w * h + 2 * w.div_ceil(2) * h.div_ceil(2)) as usize
}

/// A picture of any samples, by a simple generator.
fn noise(settings: &Settings, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    let count = samples(settings.input);
    match settings.depth {
        8 => (0..count).map(|_| next() as u8).collect(),
        depth => (0..count)
            .flat_map(|_| (next() as u16 >> (16 - depth) << (16 - depth)).to_le_bytes())
            .collect(),
    }
}

fn scaled(settings: &Settings, picture: &[u8]) -> Vec<u8> {
    let mut out = vec![7; 3];
    let mut scaler = Scaler::new(settings, &Limits::default()).unwrap();
    scaler.picture(picture, &mut out).unwrap();
    out
}

/// A picture given a row at a time, which notes the rows asked for.
struct ByRow<'a> {
    picture: &'a [u8],
    settings: Settings,
    asked: std::sync::Mutex<Vec<(bool, usize)>>,
}

impl Rows for ByRow<'_> {
    fn row(&self, chroma: bool, y: usize, out: &mut [u8]) {
        let [w, h] = self.settings.input.map(|s| s as usize);
        let bytes = if self.settings.depth > 8 { 2 } else { 1 };
        let (start, wide) = match chroma {
            true => (w * h, 2 * w.div_ceil(2)),
            false => (0, w),
        };
        let at = (start + y * wide) * bytes;
        out.copy_from_slice(&self.picture[at..at + wide * bytes]);
        self.asked.lock().unwrap().push((chroma, y));
    }
}

/// Rows asked for one at a time make the picture that all of them at once do, on one thread each
/// once and in order, and a picture after another has rows of its own.
#[test]
fn a_picture_read_by_rows_comes_out_the_same() {
    let tone_mapped = tone_mapped(Transfer::Pq, [0.0, 1000.0]);
    let sizes = [
        ([64, 48], [64, 48]),
        ([65, 47], [33, 24]),
        ([64, 48], [8, 6]),
        ([16, 16], [50, 40]),
        ([3, 1], [5, 7]),
    ];
    for (depth, colour) in [(8, Colour::Keep), (10, Colour::Keep), (10, tone_mapped)] {
        for (input, output) in sizes {
            let settings = Settings {
                depth,
                colour,
                ..settings(input, output)
            };
            for threads in [1, 3] {
                let threads = Threads::new(threads);
                let mut scaler = Scaler::threaded(&settings, threads, &Limits::default()).unwrap();
                for seed in [3, 4] {
                    let picture = noise(&settings, seed);
                    let given = ByRow {
                        picture: &picture,
                        settings,
                        asked: std::sync::Mutex::default(),
                    };
                    let mut out = vec![7; 3];
                    scaler.rows(&given, &mut out).unwrap();
                    assert!(out == scaled(&settings, &picture), "{settings:?}, {seed}");
                    let asked = given.asked.into_inner().unwrap();
                    for (chroma, high) in [(false, input[1]), (true, input[1].div_ceil(2))] {
                        let rows = asked.iter().filter(|a| a.0 == chroma).map(|a| a.1);
                        let rows: Vec<usize> = rows.collect();
                        if colour == Colour::Keep {
                            assert_eq!(rows, (0..high as usize).collect::<Vec<_>>());
                        }
                    }
                }
            }
        }
    }
}

/// NV12's bytes `picture`, of `size`, as I420.
fn apart(size: [u32; 2], picture: &[u8]) -> Vec<u8> {
    let (luma, chroma) = picture.split_at((size[0] * size[1]) as usize);
    let of = |channel| chroma.iter().skip(channel).step_by(2);
    luma.iter().chain(of(0)).chain(of(1)).copied().collect()
}

/// A picture that lends the rows of the first `lends` of its planes, all of them only from 4 on:
/// below that not a plane's last.
struct Lent<'a> {
    rows: ByRow<'a>,
    apart: Vec<u8>,
    lends: usize,
}

impl Rows for Lent<'_> {
    fn row(&self, chroma: bool, y: usize, out: &mut [u8]) {
        self.rows.row(chroma, y, out);
    }

    fn line(&self, plane: usize, y: usize) -> Option<&[u8]> {
        let [w, h] = self.rows.settings.input.map(|s| s as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let (start, wide, high) = match plane {
            0 => (0, w, h),
            _ => (w * h + (plane - 1) * cw * ch, cw, ch),
        };
        let lent = plane < self.lends && (self.lends > 3 || y + 1 < high);
        lent.then(|| &self.apart[start + y * wide..][..wide])
    }
}

/// Rows read where they lie make the picture that copies of them do, also where only some are
/// lent, and with Cb and Cr put out apart it is that picture's bytes in another order.
#[test]
fn rows_lent_and_planes_put_out_make_the_same_picture() {
    for (input, output) in [
        ([64, 48], [40, 30]),
        ([65, 47], [33, 25]),
        ([16, 16], [50, 41]),
        ([3, 1], [5, 7]),
    ] {
        let settings = settings(input, output);
        let picture = noise(&settings, 6);
        let mut scaler = Scaler::new(&settings, &Limits::default()).unwrap();
        let pairs = scaled(&settings, &picture);
        for lends in 0..5 {
            let given = Lent {
                rows: ByRow {
                    picture: &picture,
                    settings,
                    asked: std::sync::Mutex::default(),
                },
                apart: apart(input, &picture),
                lends,
            };
            for planes in [true, false] {
                assert_eq!(scaler.set_planes(planes), planes);
                let mut out = vec![7; 3];
                scaler.rows(&given, &mut out).unwrap();
                let same = match planes {
                    true => out == apart(output, &pairs),
                    false => out == pairs,
                };
                assert!(same, "{input:?} to {output:?}, {lends} lent, {planes}");
            }
            let asked = given.rows.asked.into_inner().unwrap();
            assert_eq!(asked.is_empty(), lends > 3, "{lends} lent");
        }
    }
    // Where colours change they stay in turns.
    let settings = Settings {
        depth: 10,
        colour: tone_mapped(Transfer::Pq, [0.0, 1000.0]),
        ..settings([16, 16], [8, 8])
    };
    let mut scaler = Scaler::new(&settings, &Limits::default()).unwrap();
    assert!(!scaler.set_planes(true));
}

#[test]
fn a_picture_of_its_own_size_stays_as_it_is() {
    for size in [[1, 1], [16, 16], [37, 21]] {
        let settings = settings(size, size);
        let picture = noise(&settings, 5);
        assert_eq!(scaled(&settings, &picture), picture, "{size:?}");
    }
}

#[test]
fn ten_bits_come_out_as_the_nearest_eight() {
    // Every value, in luma and in chroma.
    let settings = Settings {
        depth: 10,
        ..settings([64, 32], [64, 32])
    };
    let values: Vec<u16> = (0..samples([64, 32]))
        .map(|i| (i * 7 % 1024) as u16)
        .collect();
    let picture: Vec<u8> = values.iter().flat_map(|v| (v * 64).to_le_bytes()).collect();
    let narrow: Vec<u8> = values
        .iter()
        .map(|v| ((v + 2) / 4).min(255) as u8)
        .collect();
    assert_eq!(scaled(&settings, &picture), narrow);
    let full = Settings {
        full_range: true,
        ..settings
    };
    let out = scaled(&full, &picture);
    for (at, (&v, &got)) in values.iter().zip(&out).enumerate() {
        let v = f64::from(v);
        let want = match at < 64 * 32 {
            true => v * 255.0 / 1023.0,
            false => (v - 512.0) * 255.0 / 1023.0 + 128.0,
        };
        assert!(
            (f64::from(got) - want.min(255.0)).abs() <= 0.501,
            "{v}: {got}"
        );
    }
}

#[test]
fn a_flat_picture_stays_flat() {
    for (input, output) in [
        ([48, 32], [32, 18]),
        ([64, 64], [8, 8]),
        ([18, 10], [50, 36]),
    ] {
        for value in [0, 16, 129, 255] {
            let settings = settings(input, output);
            let out = scaled(&settings, &vec![value; samples(input)]);
            assert_eq!(out, vec![value; samples(output)], "{input:?} to {output:?}");
        }
    }
}

#[test]
fn a_sample_alone_at_the_first_ones_place_is_still_filtered() {
    // Chroma's first of two rows is where the output's only one is, but as three rows of luma become
    // one, the filter reaches over the second too.
    let settings = Settings {
        siting: [[0.0, 1.0], [0.0, 0.0]],
        ..settings([2, 3], [2, 1])
    };
    let picture = [&[128; 6][..], &[200, 200, 0, 0]].concat();
    let out = scaled(&settings, &picture);
    // At 0 with the cubic three times as wide: the first row and those above it repeated count
    // for all but the second row and those below it.
    assert_eq!(out[..2], [128; 2]);
    let weight = |x: f64| match (x / 3.0).abs() {
        x if x < 1.0 => (1.5 * x - 2.5) * x * x + 1.0,
        x if x < 2.0 => ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0,
        _ => 0.0,
    };
    let (mut first, mut all) = (0.0, 0.0);
    for tap in -6..=6 {
        all += weight(f64::from(tap));
        first += if tap <= 0 {
            weight(f64::from(tap))
        } else {
            0.0
        };
    }
    let want = (200.0 * first / all).round() as u8;
    assert_eq!(out[2..], [want; 2]);
}

#[test]
fn vector_code_gives_its_twins_pictures() {
    let mut tried = 0;
    for depth in [8, 10] {
        for filter in [Filter::Bilinear, Filter::Bicubic] {
            for (n, (input, output)) in [
                ([96, 54], [64, 36]),
                ([96, 54], [96, 54]),
                ([64, 48], [8, 6]),
                ([63, 47], [41, 47]),
                ([20, 34], [54, 34]),
                ([1, 1], [2, 2]),
                ([33, 2], [18, 7]),
            ]
            .into_iter()
            .enumerate()
            {
                let settings = Settings {
                    depth,
                    filter,
                    full_range: n % 2 == 0,
                    siting: [[0.0, 0.5], [0.5, 0.0]],
                    ..settings(input, output)
                };
                let picture = noise(&settings, n as u32 + 1);
                let outs: Vec<Vec<u8>> = simd::sets()
                    .into_iter()
                    .map(|at| {
                        let mut out = Vec::new();
                        let limits = Limits::default();
                        let mut scaler = Scaler::at(at, &settings, &limits).unwrap();
                        scaler.picture(&picture, &mut out).unwrap();
                        out
                    })
                    .collect();
                assert_eq!(outs[0].len(), samples(output));
                assert!(outs.windows(2).all(|w| w[0] == w[1]), "{settings:?}");
                tried += 1;
            }
        }
    }
    assert_eq!(tried, 28);
}

#[test]
fn vector_code_filters_any_rows_down_as_its_twin_does() {
    // Two bytes a sample above 8 bits, and rows that hold all samples, all but one and none.
    let rows: Vec<Vec<u8>> = (0..MOST)
        .map(|n| noise(&settings([40, 2], [40, 2]), n as u32 + 1))
        .collect();
    for (depth, bytes) in [(8, 1), (10, 2), (12, 2)] {
        for count in (1..=9).chain([MOST - 1, MOST]) {
            let weights: Vec<i16> = (0..count)
                .map(|n| (16384 / count) as i16 + if n % 2 == 0 { 9 } else { -7 })
                .collect();
            for width in [1, 7, 8, 9, 16, 31, 40] {
                for held in [width, width - 1, 0] {
                    let cut = |(n, row): (usize, &'_ Vec<u8>)| {
                        let samples = if n + 1 == count { held } else { width };
                        row[..samples * bytes].to_vec()
                    };
                    let rows: Vec<Vec<u8>> = rows.iter().take(count).enumerate().map(cut).collect();
                    let rows: Vec<&[u8]> = rows.iter().map(Vec::as_slice).collect();
                    let outs = simd::sets().into_iter().map(|at| {
                        let mut out = vec![-1; width];
                        simd::down(at, &rows, &weights, depth, &mut out);
                        out
                    });
                    let outs: Vec<Vec<i16>> = outs.collect();
                    let same = outs.windows(2).all(|w| w[0] == w[1]);
                    assert!(same, "{depth} bits, {count} rows, {held} of {width}");
                }
            }
        }
    }
}

/// From BT.601's matrix to BT.709's.
const MATRIX: Colour = Colour::Matrix {
    from: Matrix {
        kr: 0.299,
        kb: 0.114,
    },
    to: Matrix {
        kr: 0.2126,
        kb: 0.0722,
    },
};

/// Tone mapping to 203 cd/m2.
const fn tone_mapped(transfer: Transfer, range: [f64; 2]) -> Colour {
    Colour::ToneMap {
        transfer,
        range,
        target: 203.0,
    }
}

#[test]
fn every_count_of_threads_gives_the_same_pictures() {
    for colour in [MATRIX, tone_mapped(Transfer::Pq, [0.0, 1000.0])] {
        for output in [[64, 36], [41, 29], [30, 7]] {
            let settings = Settings {
                depth: 10,
                colour,
                ..settings([66, 50], output)
            };
            let picture = noise(&settings, 9);
            let made = [1, 2, 3, 7, 64].map(|count| {
                let mut out = Vec::new();
                let threads = Threads::new(count);
                let mut scaler = Scaler::threaded(&settings, threads, &Limits::default()).unwrap();
                scaler.picture(&picture, &mut out).unwrap();
                out
            });
            assert!(made.windows(2).all(|w| w[0] == w[1]), "{settings:?}");
            assert_eq!(made[0], scaled(&settings, &picture));
        }
    }
}

#[test]
fn numbers_no_display_has_are_refused() {
    let limits = Limits::default();
    let new = |colour| {
        let settings = Settings {
            colour,
            ..settings([16, 16], [16, 16])
        };
        Scaler::new(&settings, &limits).map(|_| ())
    };
    assert!(new(tone_mapped(Transfer::Pq, [5.0, 300.0])).is_ok());
    for range in [
        [-1.0, 1000.0],
        [203.0, 1000.0],
        [10.0, 5.0],
        [0.0, 10_001.0],
        [f64::NAN, 1000.0],
        [0.0, f64::NAN],
    ] {
        assert!(new(tone_mapped(Transfer::Pq, range)).is_err(), "{range:?}");
    }
}

#[test]
fn vector_code_changes_colours_as_its_twins_do() {
    for colour in [
        MATRIX,
        tone_mapped(Transfer::Pq, [0.005, 1000.0]),
        tone_mapped(Transfer::Pq, [0.0, 150.0]),
        tone_mapped(Transfer::Hlg, [0.0, 1000.0]),
    ] {
        for (n, (input, output)) in [
            ([96, 54], [64, 36]),
            ([64, 48], [8, 6]),
            ([37, 21], [37, 21]),
            ([20, 34], [150, 34]),
            ([1, 1], [2, 2]),
        ]
        .into_iter()
        .enumerate()
        {
            for (depth, full_range) in [(8, false), (10, false), (10, true), (12, true)] {
                let settings = Settings {
                    depth,
                    full_range,
                    colour,
                    ..settings(input, output)
                };
                let picture = noise(&settings, n as u32 + 1);
                let made = simd::sets().into_iter().map(|at| {
                    let mut out = Vec::new();
                    let mut scaler = Scaler::at(at, &settings, &Limits::default()).unwrap();
                    scaler.picture(&picture, &mut out).unwrap();
                    out
                });
                let made: Vec<Vec<u8>> = made.collect();
                assert_eq!(made[0].len(), samples(output));
                assert!(made.windows(2).all(|w| w[0] == w[1]), "{settings:?}");
            }
        }
    }
}

#[test]
fn a_change_of_matrix_keeps_greys_and_moves_colours() {
    let settings = Settings {
        colour: MATRIX,
        ..settings([16, 16], [16, 16])
    };
    let of = |[y, cb, cr]: [u8; 3]| {
        let mut picture = vec![y; 256];
        picture.extend([cb, cr].repeat(64));
        let out = scaled(&settings, &picture);
        [out[0], out[256], out[257]]
    };
    for grey in [0, 16, 100, 235, 255] {
        assert_eq!(of([grey, 128, 128]), [grey, 128, 128]);
    }
    // Pure red, green and blue: the codes of each matrix, rounded.
    for (from, to) in [
        ([81, 90, 240], [63, 102, 240]),
        ([145, 54, 34], [173, 42, 26]),
        ([41, 240, 110], [32, 240, 118]),
    ] {
        let near = of(from)
            .into_iter()
            .zip(to)
            .all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near, "{from:?}: {:?}", of(from));
    }
}

#[test]
fn no_sum_outgrows_its_integers() {
    let mut most = 0;
    for output in 1..=640u32 {
        // From eight times smaller to four times larger, at every place a chroma sample sits.
        let input = (output * 7 % 641).clamp(output.div_ceil(4), output * 8);
        for (from, to) in [(0.0, 0.0), (0.5, 1.0), (1.0, 0.5)] {
            let [from, to] = [from, to].map(Grid::chroma);
            for (from, to) in [
                (Grid::LUMA, Grid::LUMA),
                (from, to),
                (from, Grid::LUMA),
                (Grid::LUMA, to),
            ] {
                let every = |grid: Grid| grid.every as usize;
                let along = Along {
                    source: (input as usize).div_ceil(every(from)),
                    count: (output as usize).div_ceil(every(to)),
                    ratio: f64::from(input) / f64::from(output),
                    from,
                    to,
                };
                let taps = Taps::new(&along, Filter::Bicubic, f64::from(plain::ONE), 8);
                assert!(taps.each() <= MOST);
                for at in 0..taps.len() {
                    let (first, weights) = taps.at(at);
                    let sum: i32 = weights.iter().map(|&w| i32::from(w)).sum();
                    assert_eq!(sum, plain::ONE);
                    let above: i32 = weights.iter().map(|&w| i32::from(w.max(0))).sum();
                    most = most.max(above);
                    let end = first + PAD as i32 + weights.len() as i32;
                    assert!(first >= -(PAD as i32) && end <= input as i32 + 2 * PAD as i32);
                }
            }
        }
    }
    // A row filtered down: the largest sample is 255 of 64ths, or 1023 of 16ths.
    assert!(most * 5 < plain::ONE * 6, "{most}");
    let row = 255 * 64 * i64::from(most) / i64::from(plain::ONE);
    assert!(row < i64::from(i16::MAX));
    assert!(row * i64::from(2 * most - plain::ONE) < i64::from(i32::MAX) / 2);
}

#[test]
fn what_no_scaler_takes_is_refused() {
    let good = settings([64, 48], [32, 24]);
    let refused = |settings: Settings| Scaler::new(&settings, &Limits::default()).unwrap_err();
    for wrong in [
        settings([0, 48], [32, 24]),
        settings([64, 48], [32, 0]),
        settings([MAX_SIDE + 1, 48], [MAX_SIDE, 24]),
        Settings { depth: 9, ..good },
        Settings {
            siting: [[0.0, f32::NAN], [0.0; 2]],
            ..good
        },
        Settings {
            colour: Colour::Matrix {
                from: Matrix { kr: 0.5, kb: 0.5 },
                to: Matrix { kr: 0.2, kb: 0.1 },
            },
            ..good
        },
    ] {
        assert!(matches!(refused(wrong), Error::Invalid { .. }), "{wrong:?}");
    }
    let small = settings([64, 48], [7, 24]);
    assert!(matches!(refused(small), Error::Unsupported { .. }));
    let tight = Limits {
        max_allocation: 64 * 48,
        ..Limits::default()
    };
    assert!(Scaler::new(&good, &tight).is_err());
    let mut scaler = Scaler::new(&good, &Limits::default()).unwrap();
    let mut out = Vec::new();
    let short = vec![0; samples([64, 48]) - 1];
    assert!(scaler.picture(&short, &mut out).is_err());
    assert!(out.is_empty());
}

#[test]
fn a_coding_that_says_what_bt2020_does_gives_its_pictures() {
    let settings = Settings {
        depth: 10,
        colour: tone_mapped(Transfer::Pq, [0.0, 1000.0]),
        ..settings([64, 48], [64, 48])
    };
    let picture = noise(&settings, 3);
    let limits = Limits::default();
    let mut scaler = Scaler::new(&settings, &limits).unwrap();
    let mut exact = Vec::new();
    scaler.picture(&picture, &mut exact).unwrap();
    // Narrow-range luma and chroma as shares of 1023.
    let bt2020 = Matrix {
        kr: 0.2627,
        kb: 0.0593,
    };
    let coding = Coding {
        zeros: [64.0, 512.0, 512.0].map(|zero| zero / 1023.0),
        signals: bt2020
            .to_rgb()
            .map(|[y, b, r]| [y / 876.0, b / 896.0, r / 896.0].map(|k| k * 1023.0)),
        light: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
    scaler.code(&coding).unwrap();
    let mut made = Vec::new();
    scaler.picture(&picture, &mut made).unwrap();
    // Light between two places of the table is read off a line, where Y'CbCr's takes the nearest's.
    let same = exact.iter().zip(&made).filter(|(a, b)| a == b).count();
    assert!(same * 50 > 49 * exact.len(), "{same} of {}", exact.len());

    // Samples as far off as numbers go stay within the codes, and numbers that aren't any don't come
    // this far.
    for far in [65_536.0, -65_536.0] {
        let wild = Coding {
            zeros: [far; 3],
            signals: [[far; 3], [-far; 3], [far; 3]],
            light: [[far; 3]; 3],
        };
        scaler.code(&wild).unwrap();
        scaler.picture(&picture, &mut made).unwrap();
    }
    let none = Coding {
        zeros: [f64::NAN; 3],
        ..coding
    };
    assert!(scaler.code(&none).is_err());
    // Only PQ pictures that are tone-mapped have one.
    for colour in [
        Colour::Keep,
        MATRIX,
        tone_mapped(Transfer::Hlg, [0.0, 1000.0]),
    ] {
        let settings = Settings { colour, ..settings };
        let mut scaler = Scaler::new(&settings, &limits).unwrap();
        assert!(scaler.code(&coding).is_err(), "{colour:?}");
    }
}

/// At ratios like 3 to 2 every four samples across are the ones before them some places on, and the kernel
/// for that is taken, which [`vector_code_gives_its_twins_pictures`] holds to its twin.
#[cfg(target_arch = "x86_64")]
#[test]
fn fours_that_differ_in_place_alone_are_told() {
    let one = f64::from(plain::ONE);
    for (input, output, apart) in [
        (1920, 1280, Some(6)),
        (96, 64, Some(6)),
        (1920, 960, Some(8)),
        (1920, 854, None),
        (1440, 1280, None),
    ] {
        for grid in [Grid::LUMA, Grid::chroma(0.0), Grid::chroma(0.5)] {
            let every = grid.every as usize;
            let along = Along {
                source: input / every,
                count: output / every,
                ratio: input as f64 / output as f64,
                from: grid,
                to: grid,
            };
            let taps = Taps::across(&along, Filter::Bicubic, one);
            assert_eq!(
                taps.alike().map(|(_, apart)| apart),
                apart,
                "{input} {output}"
            );
        }
    }
}
