use super::*;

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
