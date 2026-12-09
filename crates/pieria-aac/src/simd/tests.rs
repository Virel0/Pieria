//! The code for wider instructions against its twin, bit for bit, any NaN equal to any NaN,
//! where this processor has the instructions; elsewhere both are the twin and these check
//! nothing more.

use pieria_headers::aac::parse_adts;

use crate::Decoder;
use crate::sbr::qmf::Complex;
use crate::twins::{self, Kind};

/// A sequence of numbers that looks random enough, from `seed`.
fn numbers(seed: u32) -> impl Iterator<Item = u32> {
    let mut x = seed;
    std::iter::repeat_with(move || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        x
    })
}

/// Values of every size from `seed`: zero, tiny and huge among them, and with `wild`,
/// infinite and not a number.
fn values(seed: u32, n: usize, wild: bool) -> Vec<f32> {
    numbers(seed)
        .take(n)
        .map(|v| match v >> 28 {
            0 => 0.0,
            1 => f32::from_bits(v),
            2 if wild => f32::INFINITY,
            3 if wild => f32::NAN,
            _ => {
                let e = (v >> 20 & 0xff) as i32 % 60 - 40;
                (v as i32 >> 8) as f32 * 2f32.powi(e) / 8_388_608.0
            }
        })
        .collect()
}

/// Whether two values are the same bits, or both not a number.
fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
}

fn same_all(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(*x, *y))
}

fn flat(c: &[Complex]) -> Vec<f32> {
    c.iter().flat_map(|x| [x.re, x.im]).collect()
}

/// A test file's name and bytes.
macro_rules! stream {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("../../tests/files/", $name)).as_slice(),
        )
    };
}

/// Every frame of each stream, from the state the decoder had before it, through the twin
/// against the decoder's own path, which takes the wider instructions where the processor has
/// them: one channel, a pair, and one channel given as two with parametric stereo.
#[test]
fn every_frame_of_the_test_files_matches_its_twin() {
    let files = [
        stream!("sbr-decode-mono.aac"),
        stream!("sbr-decode-pair.aac"),
        stream!("sbr-decode-coupled.aac"),
        stream!("sbr-decode-refusals.aac"),
        stream!("sbr-decode-refusals-pair.aac"),
        stream!("sbr-decode-transitions.aac"),
        stream!("sbr-decode-invf-changes.aac"),
        stream!("at-he-stereo-48k-clicks.aac"),
        stream!("at-hev2-stereo-44k-sine.aac"),
        stream!("ps-decode-a.aac"),
        stream!("ps-decode-late.aac"),
        stream!("ps-decorrelate-34.aac"),
    ];
    for (name, data) in files {
        let header = parse_adts(data).unwrap();
        let mut decoder =
            Decoder::new_sbr(header.sample_rate, header.channel_configuration).unwrap();
        let (mut at, mut frames) = (0, 0);
        while at < data.len() {
            let before = decoder.sbr_element().cloned();
            at += decoder.decode_adts(&data[at..]).unwrap().1;
            let Some(mut twin) = before else {
                continue;
            };
            let fill = decoder.sbr_data().first().map(|f| &f.bytes[..f.len]);
            let mut out = vec![0.0; decoder.block().samples.len()];
            twin.frame_inlined::<false>(fill, decoder.core(), &mut out);
            let ours = decoder.block().samples;
            assert!(same_all(&out, ours), "{name} frame {frames}");
            frames += 1;
        }
        assert!(frames > 1, "{name}");
    }
}

/// Frames of SBR data cut from numbers, over cores of every size, for each kind of element:
/// mostly refused, which still runs the filter banks.
#[test]
fn frames_of_any_data_match_their_twin() {
    for seed in 0..24 {
        let bytes: Vec<u8> = numbers(seed).take(4096).map(|v| (v >> 24) as u8).collect();
        let cores: Vec<Vec<f32>> = (0..8)
            .map(|f| values(seed * 8 + f, 2048, seed % 2 == 0))
            .collect();
        let frames: Vec<(Option<&[u8]>, &[f32])> = cores
            .iter()
            .enumerate()
            .map(|(f, core)| (bytes.get(f * 64..f * 64 + 40 + f), core.as_slice()))
            .collect();
        for kind in [Kind::Single, Kind::Pair, Kind::Stereo] {
            if let (Some(wide), twin) = twins::sbr_frames(seed as usize % 12, kind, &frames) {
                assert!(same_all(&wide, &twin), "seed {seed}, {kind:?}");
            }
        }
    }
}

/// The loops kept out of line, on values of every size, some sets without infinities and
/// NaNs, which would hide every other difference in the sums they reach.
#[test]
fn the_loops_kept_out_of_line_match_their_twins() {
    for seed in 0..64 {
        let v = values(seed, 640, seed % 2 == 0);
        if let (Some(wide), twin) = twins::fold(&v) {
            assert!(same_all(&wide, &twin), "fold, seed {seed}");
        }
        for n in [1, 5, 8, 31] {
            if let (Some(wide), twin) = twins::whiten(&v[..10 * n]) {
                assert!(
                    same_all(&flat(&wide), &flat(&twin)),
                    "whiten {n}, seed {seed}"
                );
            }
            if let (Some(wide), twin) = twins::adjust_run(&v[..9 * n]) {
                assert!(
                    same_all(&flat(&wide), &flat(&twin)),
                    "adjust {n}, seed {seed}"
                );
            }
        }
        let wide_values: Vec<f64> = v.iter().map(|&x| f64::from(x)).collect();
        if let (Some(wide), twin) = twins::sums(&wide_values) {
            let (wide, twin) = (wide.as_flattened(), twin.as_flattened());
            let same64 = |a: &f64, b: &f64| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan();
            let all = wide.iter().flatten().zip(twin.iter().flatten());
            assert!(all.clone().all(|(a, b)| same64(a, b)), "sums, seed {seed}");
        }
    }
}

/// The banks' modulation of one slot, written in AVX2 instructions, against its twin, on
/// values of every size: some sets without infinities and NaNs, which would hide every other
/// difference in the sums they reach.
#[test]
fn the_banks_modulation_matches_its_twin() {
    for seed in 0..400 {
        let v = values(seed, 128, seed % 2 == 0);
        // Some slots of one value alone, which reaches every output through one path.
        let v = if seed % 5 == 1 {
            let at = (seed as usize / 5) % 128;
            (0..128).map(|i| if i == at { v[0] } else { 0.0 }).collect()
        } else {
            v
        };
        if let (Some(wide), twin) = twins::analysis(&v[..64]) {
            assert!(
                same_all(&flat(&wide), &flat(&twin)),
                "analysis, seed {seed}"
            );
        }
        if let (Some(wide), twin) = twins::synthesis(&v) {
            assert!(same_all(&wide, &twin), "synthesis, seed {seed}");
        }
    }
}

/// Parametric stereo's mixing of one slot, written in AVX2 instructions, against its twin, on
/// mixes, signals and steps of every size.
#[test]
fn the_stereo_mixing_matches_its_twin() {
    for seed in 0..200 {
        let mut v = values(seed, 8 * 64 * 2 + 4 * 64, seed % 2 == 0);
        // A step along the envelope as the mixing takes it, 1/n to 1.
        v.push((seed % 7 + 1) as f32 / 7.0);
        if let (Some(wide), twin) = twins::ps_mix(&v) {
            assert!(same_all(&flat(&wide), &flat(&twin)), "seed {seed}");
        }
    }
}
