use pieria_core::{Error, Limit, Limits, Threads};

use super::*;

/// `len` samples between −`level` and `level`, from a fixed sequence.
pub(super) fn samples(len: usize, level: f32, seed: u64) -> Vec<f32> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            level * ((state >> 40) as f32 / (1u64 << 23) as f32 - 1.0)
        })
        .collect()
}

fn bytes(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

fn audio(channels: u16, delay: u64) -> Audio {
    Audio::new(channels, 44_100, delay, &Limits::default()).unwrap()
}

fn score(reference: &[f32], copy: &[f32], audio: &Audio, threads: usize) -> Result<Noise, Error> {
    let limits = Limits::default();
    let (a, b) = (bytes(reference), bytes(copy));
    noise(&a[..], &b[..], audio, &limits, Threads::new(threads))
}

/// The same numbers, bit for bit, not-a-number included.
fn same(a: &Noise, b: &Noise) -> bool {
    let bits = |n: &Noise| {
        let mut v = vec![
            n.snr.to_bits(),
            n.nmr.to_bits(),
            n.bad.to_bits(),
            n.frames as u64,
        ];
        v.extend(n.bands.iter().map(|b| b.map_or(1, f64::to_bits)));
        v
    };
    bits(a) == bits(b)
}

#[test]
fn snr_is_the_energy_ratio() {
    let r = samples(2 * 44_100, 0.5, 1);
    // Copies 0.9 times as loud: the difference has 1% of the energy, 20 dB.
    let o: Vec<f32> = r.iter().map(|&x| x * 0.9).collect();
    let got = score(&r, &o, &audio(2, 0), 1).unwrap();
    assert!((got.snr - 20.0).abs() < 1e-4, "{got:?}");
    assert!(got.nmr < 0.0 && got.bad == 0.0, "{got:?}");
    assert_eq!(got.frames, 2 * ((44_100 - 512 - 1) / 256 + 1));
}

#[test]
fn every_thread_count_gives_the_same_numbers() {
    let r = samples(3 * 120_000, 0.4, 2);
    let o: Vec<f32> = r
        .iter()
        .zip(samples(r.len(), 0.05, 3))
        .map(|(a, b)| a + b)
        .collect();
    let one = score(&r, &o, &audio(3, 0), 1).unwrap();
    assert!(one.frames > 3 * 400, "{one:?}");
    for threads in [2, 3, 8] {
        assert!(same(&score(&r, &o, &audio(3, 0), threads).unwrap(), &one));
    }
}

#[test]
fn the_copy_is_compared_after_its_delay() {
    let r = samples(2 * 20_000, 0.4, 4);
    let o: Vec<f32> = r
        .iter()
        .zip(samples(r.len(), 0.02, 5))
        .map(|(a, b)| a + b)
        .collect();
    let plain = score(&r, &o, &audio(2, 0), 2).unwrap();
    // The same copy after 1024 other samples per channel, and with a longer tail: both left out.
    let mut late = samples(2 * 1024, 0.9, 6);
    late.extend(&o);
    late.extend(samples(2 * 300, 0.9, 7));
    assert!(same(&score(&r, &late, &audio(2, 1024), 2).unwrap(), &plain));
    // Without the delay, the copy isn't lined up.
    assert!(score(&r, &late, &audio(2, 0), 2).unwrap().snr < 0.0);
}

#[test]
fn the_shorter_input_sets_the_length() {
    let r = samples(2 * 10_000, 0.4, 8);
    let o: Vec<f32> = r.iter().map(|&x| x * 0.99).collect();
    let short = score(&r[..2 * 6000], &o[..2 * 6000], &audio(2, 0), 1).unwrap();
    assert!(same(
        &score(&r[..2 * 6000], &o, &audio(2, 0), 1).unwrap(),
        &short
    ));
    assert!(same(
        &score(&r, &o[..2 * 6000], &audio(2, 0), 1).unwrap(),
        &short
    ));
}

#[test]
fn an_exact_copy_has_no_noise() {
    let r = samples(5000, 0.4, 9);
    let got = score(&r, &r, &audio(1, 0), 1).unwrap();
    assert_eq!(got.nmr, f64::NEG_INFINITY);
    assert_eq!(got.bad, 0.0);
    assert!(got.bands.iter().all(|&b| b == Some(f64::NEG_INFINITY)));
    assert!(got.snr > 290.0, "{got:?}");
}

#[test]
fn silence_or_too_few_samples_count_no_frame() {
    let quiet = vec![0.0; 2 * 4000];
    let got = score(&quiet, &samples(quiet.len(), 0.1, 10), &audio(2, 0), 1).unwrap();
    assert_eq!(got.frames, 0);
    assert!(got.nmr.is_nan() && got.bad.is_nan() && got.bands[0].unwrap().is_nan());
    // 512 samples are a frame but need one more after it, as the frames start while
    // 513 or more remain.
    let r = samples(512, 0.4, 11);
    let o: Vec<f32> = r.iter().map(|&x| x * 0.9).collect();
    assert_eq!(score(&r, &o, &audio(1, 0), 1).unwrap().frames, 0);
    let r = samples(513, 0.4, 11);
    let o: Vec<f32> = r.iter().map(|&x| x * 0.9).collect();
    assert_eq!(score(&r, &o, &audio(1, 0), 1).unwrap().frames, 1);
}

#[test]
fn inputs_are_refused_before_scoring() {
    let r = samples(2 * 2000, 0.4, 12);
    let invalid = |at, what| Err(Error::Invalid { at, what });
    // Ending in part of a sample: 3 channels of 4 bytes.
    let a = bytes(&r[..3 * 1000]);
    let mut b = a.clone();
    b.pop();
    let three = audio(3, 0);
    let got = noise(&a[..], &b[..], &three, &Limits::default(), Threads::ONE);
    assert_eq!(got, invalid(11_988, "not a whole number of samples"));
    // Nothing left once the delay is skipped.
    let none = score(&r, &r[..2 * 100], &audio(2, 100), 1);
    assert_eq!(none, invalid(0, "no sample to compare"));
    // A sample that isn't a number, or is too large, at its place in the copy.
    let what = "a sample that isn't a number within ±1e30, in the copy scored";
    for bad in [
        f32::NAN,
        f32::INFINITY,
        -3e38,
        f32::from_bits(LARGEST.to_bits() + 1),
    ] {
        let mut o = r.clone();
        o[2 * 1500 + 1] = bad;
        for threads in [1, 3] {
            let got = score(&r, &o, &audio(2, 0), threads);
            assert_eq!(got, invalid(4 * (2 * 1500 + 1), what), "{bad}");
        }
    }
}

#[test]
fn layouts_out_of_range_are_refused() {
    let limits = Limits::default();
    assert_eq!(
        Audio::new(0, 48_000, 0, &limits),
        Err(Error::Invalid {
            at: 0,
            what: "audio with no channel"
        })
    );
    assert_eq!(
        Audio::new(2, 32_000, 0, &limits),
        Err(Error::Unsupported {
            at: 0,
            what: "a sample rate below 40 kHz"
        })
    );
    let small = Limits {
        max_allocation: 1 << 20,
        ..limits
    };
    // A worker holds 20 bytes per sample of each channel, for 16,640 samples.
    assert!(Audio::new(3, 48_000, 0, &small).is_ok());
    assert_eq!(
        Audio::new(4, 48_000, 0, &small),
        Err(Error::TooLarge {
            at: 0,
            limit: Limit::Allocation
        })
    );
}

#[test]
fn a_worker_must_fit_in_the_limits() {
    // 504 channels take 168 MB a worker, past the default 64 MiB.
    let too_large = Err(Error::TooLarge {
        at: 0,
        limit: Limit::Allocation,
    });
    assert_eq!(Audio::new(504, 44_100, 0, &Limits::default()), too_large);
    assert!(Audio::new(201, 44_100, 0, &Limits::default()).is_ok());
    assert_eq!(Audio::new(202, 44_100, 0, &Limits::default()), too_large);
}

#[test]
fn all_workers_together_keep_to_the_limits() {
    let each = 20 * 16_640 * 2;
    let limits = Limits {
        max_allocation: 3 * each,
        ..Limits::default()
    };
    let two = Audio::new(2, 44_100, 0, &limits).unwrap();
    let count = |threads| workers(&two, &limits, Threads::new(threads)).unwrap().get();
    assert_eq!((count(1), count(2), count(3), count(8)), (1, 2, 3, 3));
    // Fewer workers than asked give the same numbers.
    let r = samples(2 * 100_000, 0.4, 13);
    let o: Vec<f32> = r.iter().map(|&x| x * 0.98).collect();
    let (a, b) = (bytes(&r), bytes(&o));
    let all = noise(&a[..], &b[..], &two, &limits, Threads::new(8)).unwrap();
    assert!(same(&all, &score(&r, &o, &two, 1).unwrap()));
}

#[test]
fn blocks_are_added_as_they_come_not_kept() {
    // Seven blocks, with room for one element: nothing is held per block.
    let r = samples(100_000, 0.4, 14);
    let o: Vec<f32> = r.iter().map(|&x| x * 0.98).collect();
    let limits = Limits {
        max_elements: 1,
        ..Limits::default()
    };
    let (a, b) = (bytes(&r), bytes(&o));
    for threads in [1, 3] {
        let got = noise(&a[..], &b[..], &audio(1, 0), &limits, Threads::new(threads));
        assert!(same(
            &got.unwrap(),
            &score(&r, &o, &audio(1, 0), 1).unwrap()
        ));
    }
}

#[test]
fn the_largest_samples_give_numbers() {
    // Samples of ±1e30 against silence: every frame is all error, and nothing overflows.
    let r: Vec<f32> = (0..4096)
        .map(|i| if i % 2 == 0 { LARGEST } else { -LARGEST })
        .collect();
    let got = score(&r, &vec![0.0; r.len()], &audio(1, 0), 1).unwrap();
    assert_eq!((got.frames, got.bad), (14, 100.0), "{got:?}");
    assert!(got.nmr.is_finite() && got.nmr > 0.0, "{got:?}");
    assert!(got.snr.abs() < 1e-9, "{got:?}");
    // ±3e38, beyond them, are refused rather than overflowing the transform.
    let r: Vec<f32> = r.iter().map(|&x| x * 3e8).collect();
    let got = score(&r, &vec![0.0; r.len()], &audio(1, 0), 1);
    let what = "a sample that isn't a number within ±1e30, in the reference";
    assert_eq!(got, Err(Error::Invalid { at: 0, what }));
}

#[test]
fn bands_without_bins_have_no_value() {
    let r = samples(2 * 20_000, 0.4, 15);
    let o: Vec<f32> = r
        .iter()
        .zip(samples(r.len(), 0.05, 16))
        .map(|(a, b)| a + b)
        .collect();
    let empty = |rate| {
        let audio = Audio::new(2, rate, 0, &Limits::default()).unwrap();
        let got = score(&r, &o, &audio, 2).unwrap();
        assert!(got.bands.iter().flatten().all(|b| b.is_finite()), "{got:?}");
        let none = got.bands.iter().zip(BANDS).filter(|(b, _)| b.is_none());
        none.map(|(_, from)| from).collect::<Vec<_>>()
    };
    assert_eq!(empty(48_000), []);
    assert_eq!(empty(88_200), [200, 400]);
    assert_eq!(empty(96_000), [200, 400, 770]);
    assert_eq!(empty(192_000), [100, 200, 400, 510, 770, 920, 1270]);
}
