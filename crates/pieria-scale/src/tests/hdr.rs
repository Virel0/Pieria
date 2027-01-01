//! Pictures of another coding as HDR10's ([`Colour::Hdr10`]), against the maths in 64-bit floats.

use super::*;

/// BT.2100's ICtCp, its I, Ct and Cp as a picture's three channels: an ordinary coding that isn't
/// Y'CbCr.
const ICTCP: Coding = Coding {
    zeros: [0.0, 0.5, 0.5],
    signals: [
        [1.0, 0.008_609_037_037_932_73, 0.111_029_625_003_025_98],
        [1.0, -0.008_609_037_037_932_73, -0.111_029_625_003_025_98],
        [1.0, 0.560_031_335_710_679_1, -0.320_627_174_987_318_85],
    ],
    light: [
        [
            3.436_606_694_333_079,
            -2.506_452_118_656_270_4,
            0.069_845_424_323_191_49,
        ],
        [
            -0.791_329_555_598_928_7,
            1.983_600_451_792_291_2,
            -0.192_270_896_193_362_54,
        ],
        [
            -0.025_949_899_690_592_66,
            -0.098_913_714_711_726_43,
            1.124_863_614_402_319,
        ],
    ],
};

fn eotf(e: f64) -> f64 {
    let p = e.clamp(0.0, 1.0).powf(4096.0 / 2523.0 / 128.0);
    let over = (p - 3424.0 / 4096.0).max(0.0);
    (over / (2413.0 / 128.0 - 2392.0 / 128.0 * p)).powf(16_384.0 / 2610.0)
}

fn inverse(y: f64) -> f64 {
    let p = y.clamp(0.0, 1.0).powf(2610.0 / 16_384.0);
    let over = 3424.0 / 4096.0 + 2413.0 / 128.0 * p;
    (over / (1.0 + 2392.0 / 128.0 * p)).powf(2523.0 / 4096.0 * 128.0)
}

fn times(rows: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    rows.map(|[a, b, c]| a * v[0] + b * v[1] + c * v[2])
}

/// The codes of 10 bits of a colour of 12 in [`ICTCP`].
fn exact(colour: [u16; 3]) -> [f64; 3] {
    let mut of = [0.0; 3];
    for ((of, c), zero) in of.iter_mut().zip(colour).zip(ICTCP.zeros) {
        *of = f64::from(c) / 4095.0 - zero;
    }
    let [r, g, b] = times(&ICTCP.light, times(&ICTCP.signals, of).map(eotf)).map(inverse);
    let y = 0.2627 * r + 0.6780 * g + 0.0593 * b;
    let [cb, cr] = [(b - y) / 1.8814, (r - y) / 1.4746];
    [64.0 + 876.0 * y, 512.0 + 896.0 * cb, 512.0 + 896.0 * cr]
}

fn of_hdr10(input: [u32; 2], output: [u32; 2]) -> Settings {
    Settings {
        depth: 12,
        colour: Colour::Hdr10,
        ..settings(input, output)
    }
}

/// A picture of `size` all of one `colour`, and its samples as read from `picture`.
fn flat([w, h]: [u32; 2], [y, a, b]: [u16; 3], bits: u32) -> Vec<u8> {
    let luma = std::iter::repeat_n(y, (w * h) as usize);
    let chroma = std::iter::repeat_n([a, b], (w.div_ceil(2) * h.div_ceil(2)) as usize);
    let samples = luma.chain(chroma.flatten());
    samples
        .flat_map(|s| (s << (16 - bits)).to_le_bytes())
        .collect()
}

#[test]
fn another_coding_becomes_hdr10_as_the_maths_has_it() {
    let size = [70, 6];
    let mut scaler = Scaler::new(&of_hdr10(size, size), &Limits::default()).unwrap();
    scaler.code(&ICTCP).unwrap();
    let mut made = Vec::new();
    let (mut apart, mut count) = (0.0, 0.0);
    // Greys from black to white, and colours up to those BT.2020 doesn't have.
    let greys = (0..=4095u16).step_by(63).map(|i| [i, 2048, 2048]);
    let colours = (0..1500u32).map(|n| {
        let of = |by: u32, wide: u32| (n.wrapping_mul(by) >> 7) % wide;
        let [i, t, p] = [of(40_503, 3000) + 200, of(60_493, 900), of(30_011, 900)];
        [i as u16, (1598 + t) as u16, (1598 + p) as u16]
    });
    for colour in greys.chain(colours) {
        scaler.picture(&flat(size, colour, 12), &mut made).unwrap();
        let want = exact(colour);
        let (samples, _) = made.as_chunks::<2>();
        let samples: Vec<u16> = samples.iter().map(|s| u16::from_le_bytes(*s)).collect();
        assert!(samples.iter().all(|s| s & 63 == 0), "P010's low bits");
        let (luma, chroma) = samples.split_at(420);
        assert!(luma.iter().all(|s| *s == luma[0]), "{colour:?}");
        assert!(chroma.chunks(2).all(|s| *s == chroma[..2]), "{colour:?}");
        for (made, want) in [luma[0], chroma[0], chroma[1]].into_iter().zip(want) {
            let error = (f64::from(made >> 6) - want).abs();
            assert!(error < 0.75, "{colour:?}: {made} for {want}");
            apart += error;
            count += 1.0;
        }
    }
    // What rounding alone comes to is a quarter.
    assert!(apart / count < 0.26, "{}", apart / count);
}

#[test]
fn hdr10_is_scaled_and_the_same_on_every_count_of_threads() {
    let limits = Limits::default();
    let settings = of_hdr10([64, 48], [34, 22]);
    let colour = [2000, 2300, 1900];
    let given = noise(&settings, 7);
    let mut first = Vec::new();
    for threads in 1..5 {
        let mut scaler = Scaler::threaded(&settings, Threads::new(threads), &limits).unwrap();
        scaler.code(&ICTCP).unwrap();
        let mut made = Vec::new();
        scaler.picture(&given, &mut made).unwrap();
        assert_eq!(made.len(), 2 * samples(settings.output));
        if threads == 1 {
            first.clone_from(&made);
        }
        assert!(made == first, "{threads}");
        scaler
            .picture(&flat([64, 48], colour, 12), &mut made)
            .unwrap();
        let want = exact(colour).map(|c| c.round() as u16);
        assert_eq!(made, flat([34, 22], want, 10));
    }
}

#[test]
fn hdr10_of_an_untold_coding_is_refused() {
    let size = [16, 16];
    let mut scaler = Scaler::new(&of_hdr10(size, size), &Limits::default()).unwrap();
    let picture = flat(size, [0; 3], 12);
    assert!(scaler.picture(&picture, &mut Vec::new()).is_err());
    let narrow = Settings {
        colour: Colour::Hdr10,
        ..settings(size, size)
    };
    assert!(Scaler::deep(&narrow, &Limits::default()).is_err());
}
