use super::*;
use crate::sbr::BandSettings;

/// The modes `sbr_invf_measure.py` gave each of four noise bands, frame by frame, and the chirp
/// factors it read from ffmpeg's output from the third frame on.
const MEASURED: [(&str, [f32; 14]); 4] = [
    (
        "3333333000100000",
        [
            0.9791924, 0.9799243, 0.9799927, 0.9799992, 0.9799999, 0.2449999, 0.0612498,
            -0.0000002, 0.5437499, 0.5947264, 0.1486814, 0.0371703, -0.0000002, -0.0000003,
        ],
    ),
    (
        "1111112222023331",
        [
            0.7481866, 0.7498295, 0.7499834, 0.7499978, 0.8859367, 0.8986809, 0.8998757, 0.8999878,
            0.2249967, 0.8367178, 0.9665668, 0.9787401, 0.9798813, 0.8074699,
        ],
    ),
    (
        "2222221333111032",
        [
            0.8992582, 0.8999303, 0.8999933, 0.8999992, 0.7874996, 0.961953, 0.978308, 0.9798413,
            0.8074602, 0.7643649, 0.7535912, 0.6383977, 0.9479746, 0.9119936,
        ],
    ),
    (
        "0011130131002103",
        [
            0.5437499, 0.7306638, 0.748187, 0.9582673, 0.2395667, 0.5662092, 0.9412069, 0.7978016,
            0.6494502, 0.1623624, 0.8308462, 0.7702114, 0.6425527, 0.9483641,
        ],
    ),
];

fn modes(frame: usize) -> Vec<u8> {
    MEASURED
        .iter()
        .map(|(m, _)| m.as_bytes()[frame] - b'0')
        .collect()
}

#[test]
fn chirp_factors_follow_ffmpegs_frame_by_frame() {
    let mut chirps = Chirps::default();
    for frame in 0..16 {
        chirps.read(&modes(frame));
        chirps.update();
        if frame < 2 {
            continue;
        }
        for (band, (_, want)) in MEASURED.iter().enumerate() {
            let got = chirps.factor(band);
            let want = want[frame - 2];
            assert!(
                (got - want).abs() < 2e-6,
                "band {band} frame {frame}: {got} {want}"
            );
        }
    }
}

#[test]
fn bands_a_header_leaves_out_keep_their_factors() {
    let mut whole = Chirps::default();
    let mut gap = Chirps::default();
    for chirps in [&mut whole, &mut gap] {
        chirps.read(&[3, 3, 2, 1]);
        chirps.update();
    }
    // One band for two frames: the other three hold still.
    for mode in [0, 1] {
        gap.read(&[mode]);
        gap.update();
    }
    assert_eq!(gap.factor(3), whole.factor(3));
    assert!(gap.factor(0) < whole.factor(0));
    // Back to four: band 3 goes on from its own last mode, 1.
    gap.read(&[2, 3, 2, 0]);
    gap.update();
    whole.read(&[2, 3, 2, 0]);
    whole.update();
    assert_eq!(gap.factor(3), whole.factor(3));
}

/// A two-tap recursion x(n) = -a0 x(n - 1) - a1 x(n - 2) is predicted exactly.
#[test]
fn the_prediction_finds_a_recursion() {
    let (a0, a1) = (Complex { re: -0.3, im: 0.6 }, Complex { re: 0.2, im: -0.1 });
    let mut x = [Complex::default(); HISTORY + MAX_SLOTS];
    x[0] = Complex { re: 1.0, im: 0.0 };
    x[1] = Complex { re: 0.2, im: 0.7 };
    for n in 2..x.len() {
        let next = add(mul(a0, x[n - 1]), mul(a1, x[n - 2]));
        x[n] = scale(next, -1.0);
    }
    let (b0, b1) = predictor(&x);
    for (got, want) in [(b0, a0), (b1, a1)] {
        assert!((got.re - want.re).abs() < 1e-4, "{got:?} {want:?}");
        assert!((got.im - want.im).abs() < 1e-4, "{got:?} {want:?}");
    }
    // Whitened at factor 1, the recursion leaves nothing after its first two slots.
    let rest = (0..MAX_SLOTS).map(|l| whiten(&x, l, (b0, b1), 1.0));
    assert!(rest.map(|v| v.re.hypot(v.im)).fold(0.0f32, f32::max) < 1e-3);
}

#[test]
fn a_silent_subband_is_copied_as_it_is() {
    let x = [Complex::default(); HISTORY + MAX_SLOTS];
    let p = predictor(&x);
    assert_eq!(p, (Complex::default(), Complex::default()));
    assert_eq!(whiten(&x, 5, p, 0.98), Complex::default());
}

#[test]
fn history_keeps_only_the_subbands_below_the_range() {
    let one = Complex { re: 1.0, im: -1.0 };
    let low = vec![[one; LOW]; MAX_SLOTS];
    let mut history = [[Complex::default(); LOW]; HISTORY];
    keep(&mut history, &low, 16);
    for slot in history {
        assert!(slot[..16].iter().all(|&x| x == one));
        assert!(slot[16..].iter().all(|&x| x == Complex::default()));
    }
}

fn mul(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re * b.re - a.im * b.im,
        im: a.re * b.im + a.im * b.re,
    }
}

fn add(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re + b.re,
        im: a.im + b.im,
    }
}

/// One subband's slots for a frame: [`HISTORY`] slots before its first, then its own and the
/// next frame's first, up to [`MAX_SLOTS`].
type Column = [Complex; HISTORY + MAX_SLOTS];

/// The column of subband `k` from the history slots and the frame's.
fn column(history: &[[Complex; LOW]; HISTORY], low: &[[Complex; LOW]], k: usize) -> Column {
    let mut out = [Complex::default(); HISTORY + MAX_SLOTS];
    for (to, from) in out.iter_mut().zip(history.iter().chain(low)) {
        *to = from.get(k).copied().unwrap_or_default();
    }
    out
}

/// The prediction of one subband's slots `x`, its sums added one window of three slots at a
/// time, as the copies made it before they made four subbands' side by side.
fn predictor(x: &[Complex]) -> (Complex, Complex) {
    let wide = |c: Complex| Wide {
        re: f64::from(c.re),
        im: f64::from(c.im),
    };
    let zero = Wide::default();
    let (mut p01, mut p02, mut p11, mut p12, mut p22) = (zero, zero, zero, zero, zero);
    for w in x.windows(3) {
        let (x0, x1, x2) = (wide(w[2]), wide(w[1]), wide(w[0]));
        p01 = p01.add(x0.mul_conj(x1));
        p02 = p02.add(x0.mul_conj(x2));
        p11 = p11.add(x1.mul_conj(x1));
        p12 = p12.add(x1.mul_conj(x2));
        p22 = p22.add(x2.mul_conj(x2));
    }
    solve([p01, p02, p11, p12, p22])
}

/// Slot `l` of `x`'s frame whitened by `(a0, a1)` at chirp factor `factor`:
/// x(l) + factor a0 x(l - 1) + factor² a1 x(l - 2).
fn whiten(x: &Column, l: usize, (a0, a1): (Complex, Complex), factor: f32) -> Complex {
    let at = |i: usize| x.get(i).copied().unwrap_or_default();
    if factor == 0.0 {
        return at(l + HISTORY);
    }
    let one = mul(scale(a0, factor), at(l + 1));
    let two = mul(scale(a1, factor * factor), at(l));
    add(add(at(l + HISTORY), one), two)
}

/// The copies as they were made subband by subband, one column and prediction at a time.
fn copies_one_by_one(
    high: &mut [[Complex; SUBBANDS]],
    slots: Range<usize>,
    (history, low): (&[[Complex; LOW]; HISTORY], &[[Complex; LOW]]),
    (bands, patches): (&Bands, &Patches),
    chirps: &Chirps,
) {
    let (kx, k2) = (usize::from(bands.first()), usize::from(bands.end()));
    let rows = high
        .get_mut(slots.start.min(slots.end)..slots.end.min(high.len()))
        .unwrap_or_default();
    for row in rows.iter_mut() {
        for x in row.iter_mut().skip(kx) {
            *x = Complex::default();
        }
    }
    let mut columns: [Option<(Column, (Complex, Complex))>; LOW] = [None; LOW];
    for t in kx..k2 {
        let Some(s) = patches.source(t as u8).map(usize::from) else {
            continue;
        };
        if let Some(c @ None) = columns.get_mut(s) {
            let x = column(history, low, s);
            *c = Some((x, predictor(&x)));
        }
        let Some(Some((column, (a0, a1)))) = columns.get(s) else {
            continue;
        };
        let band = bands
            .noise()
            .iter()
            .take_while(|&&e| usize::from(e) <= t)
            .count();
        let factor = chirps.factor(band.saturating_sub(1));
        for (row, l) in rows.iter_mut().zip(slots.start..) {
            if let Some(x) = row.get_mut(t) {
                *x = whiten(column, l, (*a0, *a1), factor);
            }
        }
    }
}

/// Marsaglia's xorshift.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// A value in [-1, 1) mostly, now and then one of the values arithmetic treats apart:
    /// zeros of both signs, the smallest and largest floats, infinities and not a number.
    fn value(&mut self) -> f32 {
        const ODD: [f32; 8] = [
            0.0,
            -0.0,
            1e-40,
            -1e-38,
            3e38,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ];
        let v = self.next();
        match v % 64 {
            0..8 => ODD[(v % 8) as usize],
            8..12 => (v as f32 / 4_294_967_296.0 - 0.5) * 1e-30,
            _ => v as f32 / 2_147_483_648.0 - 1.0,
        }
    }
}

/// Two values the same: equal bits, or both not a number (`docs/decisions/simd.md`).
fn same(a: Complex, b: Complex) -> bool {
    let one = |x: f32, y: f32| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan());
    one(a.re, b.re) && one(a.im, b.im)
}

/// The copies made several source subbands side by side give the bits made one by one, for
/// every range of a sample of headers, slots of every kind of value, silent and very quiet
/// subbands, and every chirp factor.
#[test]
fn the_copies_match_them_made_one_by_one() {
    let mut noise = Noise(0x2545_f491);
    let mut tried = 0;
    for rate in [3, 4, 6, 8] {
        for (start, stop) in [(0, 0), (5, 9), (9, 14), (15, 15), (2, 11), (12, 3)] {
            for noise_bands in 0..4 {
                let settings = BandSettings {
                    start,
                    stop,
                    crossover: (start + stop) % 3,
                    frequency_scale: stop % 4,
                    alter_scale: start % 2 == 1,
                    noise_bands,
                };
                let Ok(bands) = Bands::new(rate, &settings) else {
                    continue;
                };
                let Ok(patches) = Patches::new(rate, &bands) else {
                    continue;
                };
                for round in 0..12 {
                    let mut chirps = Chirps::default();
                    for _ in 0..1 + round % 4 {
                        let modes: Vec<u8> = (0..5).map(|_| (noise.next() % 4) as u8).collect();
                        chirps.read(&modes);
                        chirps.update();
                    }
                    let mut history = [[Complex::default(); LOW]; HISTORY];
                    let mut low = vec![[Complex::default(); LOW]; MAX_SLOTS];
                    // A few subbands silent, a few very quiet, the rest anything.
                    let kind: Vec<u32> = (0..LOW).map(|_| noise.next() % 8).collect();
                    for row in history.iter_mut().chain(low.iter_mut()) {
                        for (x, &k) in row.iter_mut().zip(&kind) {
                            let (re, im) = (noise.value(), noise.value());
                            *x = match (round % 3, k) {
                                (_, 0) => Complex::default(),
                                (0, _) => Complex {
                                    re: re * 1e-3,
                                    im: im * 1e-3,
                                },
                                (_, 1) => Complex {
                                    re: re * 1e-20,
                                    im: im * 1e-20,
                                },
                                _ => Complex { re, im },
                            };
                        }
                    }
                    let from = (noise.next() % 8) as usize;
                    let to = MAX_SLOTS - (noise.next() % 8) as usize;
                    let start = [[Complex { re: 7.0, im: -7.0 }; SUBBANDS]; MAX_SLOTS];
                    let (mut got, mut want) = (start, start);
                    let source = (&history, &low[..]);
                    copies::<false>(&mut got, from..to, source, (&bands, &patches), &chirps);
                    copies_one_by_one(&mut want, from..to, source, (&bands, &patches), &chirps);
                    for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
                        assert!(same(*g, *w), "{g:?} {w:?}");
                    }
                    tried += 1;
                }
            }
        }
    }
    assert!(tried > 200, "{tried}");
}

/// The size check gives hypot's answer at and around the edge, for values that aren't
/// numbers, and for sizes too large or too small to square.
#[test]
fn the_size_check_agrees_with_hypot() {
    let mut noise = Noise(0x9e37_79b9);
    let mut values = vec![
        Wide { re: 4.0, im: 0.0 },
        Wide { re: 0.0, im: -4.0 },
        Wide {
            re: f64::NAN,
            im: 0.0,
        },
        Wide {
            re: f64::INFINITY,
            im: f64::NAN,
        },
        Wide {
            re: 1e200,
            im: 1e200,
        },
        Wide {
            re: 1e-200,
            im: -1e-200,
        },
    ];
    for _ in 0..100_000 {
        let angle = f64::from(noise.next()) / 4_294_967_296.0 * std::f64::consts::TAU;
        let size = LARGEST + (f64::from(noise.next()) / 4_294_967_296.0 - 0.5) * 0.02;
        let (re, im) = (size * angle.cos(), size * angle.sin());
        values.push(Wide { re, im });
        // The same with the last bits stepped either way.
        for step in [-2i64, -1, 1, 2] {
            let nudge = |x: f64| f64::from_bits(x.to_bits().wrapping_add_signed(step));
            values.push(Wide { re: nudge(re), im });
            values.push(Wide { re, im: nudge(im) });
        }
    }
    for v in values {
        assert_eq!(v.below_largest(), v.re.hypot(v.im) < LARGEST, "{v:?}");
    }
}
