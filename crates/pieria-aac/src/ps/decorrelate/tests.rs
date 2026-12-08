use super::*;
use crate::Decoder;
use crate::ps::hybrid::{Hybrid, MAX_SPLIT, REACH};
use crate::sbr::qmf::{SLOTS, Synthesis};
use crate::sbr::subbands;
use pieria_headers::aac::parse_adts;

/// Every frame's subbands before synthesis, from Pieria's SBR decode of a stream.
fn mono_subbands(data: &[u8]) -> Vec<[[Complex; SUBBANDS]; SLOTS]> {
    let header = parse_adts(data).unwrap();
    let mut decoder = Decoder::new_sbr(header.sample_rate, header.channel_configuration).unwrap();
    let (mut at, mut out) = (0, Vec::new());
    while at < data.len() {
        at += decoder.decode_adts(&data[at..]).unwrap().1;
        out.push(subbands(decoder.sbr_element().unwrap()));
    }
    out
}

/// The left channel of a stream with ICC 7 in every band, made from the mono SBR decode: the
/// split subbands split, every hybrid band and whole subband decorrelated, the hybrid bands
/// joined and the whole synthesized. Over the frames compared.
fn left(mono: &[u8], split: Split, frames: std::ops::Range<usize>) -> Vec<f32> {
    let z = mono_subbands(mono);
    let hybrid = Hybrid::new(split);
    let mut decorrelator = Decorrelator::new(split);
    let n = split.subbands();
    let mut synthesis = Synthesis::new();
    let mut out = Vec::new();
    for f in 0..z.len() {
        // The split subbands from 6 slots before the frame to 6 after it.
        let low: Vec<[Complex; MAX_SPLIT]> = (0..SLOTS + 2 * REACH)
            .map(|i| {
                let at = (f * SLOTS + i).checked_sub(REACH);
                let mut slot = [Complex::default(); MAX_SPLIT];
                if let Some(s) = at.and_then(|a| z.get(a / SLOTS).map(|fr| fr[a % SLOTS])) {
                    slot[..n].copy_from_slice(&s[..n]);
                }
                slot
            })
            .collect();
        let mut bands = vec![[Complex::default(); MAX_HYBRID]; SLOTS];
        hybrid.analysis(&low, &mut bands);
        let mut out_bands = vec![[Complex::default(); MAX_HYBRID]; SLOTS];
        let mut slots = [[Complex::default(); SUBBANDS]; SLOTS];
        decorrelator.slots(&bands, &z[f], &mut out_bands, &mut slots);
        for (slot, b) in slots.iter_mut().zip(&out_bands) {
            slot[..n].copy_from_slice(&hybrid.synthesis(b)[..n]);
        }
        let mut pcm = vec![0.0f32; SUBBANDS * SLOTS];
        synthesis.frame(&slots, &mut pcm);
        if frames.contains(&f) {
            out.extend_from_slice(&pcm);
        }
    }
    out
}

/// Every sample within this share of ffmpeg's peak: the streams measured 3.6e-7 at most.
const BOUND: f32 = 1e-6;

/// Frames 2 to 4, after parametric stereo's start, against ffmpeg's left channel.
fn against_ffmpeg(split: Split, ffmpeg: &[u8]) {
    let mono = include_bytes!("../../../tests/files/ps-decorrelate-mono.aac");
    let ours = left(mono, split, 2..5);
    let want: Vec<f32> = ffmpeg
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(ours.len(), want.len());
    let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let largest = ours
        .iter()
        .zip(&want)
        .fold(0.0f32, |d, (a, b)| d.max((a - b).abs()));
    println!("largest difference {:.1e} of the peak", largest / peak);
    assert!(peak > 0.01, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}

#[test]
fn ten_bands_match_ffmpeg() {
    // The 10-band setups share the 20-band split and its transient bands.
    against_ffmpeg(
        Split::Twenty,
        include_bytes!("../../../tests/files/ps-decorrelate-10-ffmpeg.f32"),
    );
}

#[test]
fn twenty_bands_match_ffmpeg() {
    against_ffmpeg(
        Split::Twenty,
        include_bytes!("../../../tests/files/ps-decorrelate-20-ffmpeg.f32"),
    );
}

#[test]
fn thirty_four_bands_match_ffmpeg() {
    against_ffmpeg(
        Split::ThirtyFour,
        include_bytes!("../../../tests/files/ps-decorrelate-34-ffmpeg.f32"),
    );
}

/// The channels: in the 20-band split, subband 0's bands 2 and 5, and 3 and 4, summed; every
/// other hybrid band and whole subband alone.
#[test]
fn channels_pair_only_alike_hybrid_bands() {
    let twenty = Decorrelator::new(Split::Twenty);
    let pairs: Vec<(usize, usize)> = twenty
        .channels
        .iter()
        .filter_map(|c| match c.source {
            Source::Hybrid(j, Some(i)) => Some((j, i)),
            _ => None,
        })
        .collect();
    assert_eq!(pairs, [(2, 5), (3, 4)]);
    assert_eq!(twenty.channels.len(), 10 + 61);
    let thirty_four = Decorrelator::new(Split::ThirtyFour);
    assert_eq!(thirty_four.channels.len(), 32 + 59);
}

/// With the transient gain at 1 (a steady tone's power), each all-pass chain keeps the power
/// of a long stretch of noise: it is all-pass.
#[test]
fn chains_keep_power() {
    for k in [3usize, 12, 22] {
        let mut c = Channel {
            source: Source::Subband(k),
            filter: all_pass(k as f64 + 0.5, 1.0 - PS_DECORRELATE_SLOPE * (k - 3) as f64),
            band: 0,
            history: [Complex::default(); HISTORY],
            links: [[Complex::default(); LINK_HISTORY]; LINKS],
        };
        let mut seed = 99u32;
        let (mut p_in, mut p_out) = (0.0f64, 0.0f64);
        for slot in 0..20000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let x = Complex {
                re: (seed >> 8) as f32 / (1 << 24) as f32 - 0.5,
                im: 0.0,
            };
            let y = c.step(x, slot);
            p_in += f64::from(x.re * x.re);
            p_out += f64::from(y.re * y.re + y.im * y.im);
        }
        assert!((p_out / p_in - 1.0).abs() < 0.02, "{k}: {}", p_out / p_in);
    }
}

/// Silence after noise brings every link's and every transient's state to 0. Left alone they
/// would settle on the smallest subnormals, where rounding holds a product with a factor above
/// one half, and every slot after would compute on subnormals.
#[test]
fn silence_settles_at_zero() {
    let mut seed = 7u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
    };
    let mut hybrid = vec![[Complex::default(); MAX_HYBRID]; SLOTS];
    let mut subbands = vec![[Complex::default(); SUBBANDS]; SLOTS];
    let values = hybrid.iter_mut().flatten();
    for c in values.chain(subbands.iter_mut().flatten()) {
        *c = Complex {
            re: noise(),
            im: noise(),
        };
    }
    let quiet_hybrid = vec![[Complex::default(); MAX_HYBRID]; SLOTS];
    let quiet_subbands = vec![[Complex::default(); SUBBANDS]; SLOTS];
    for split in [Split::Twenty, Split::ThirtyFour] {
        let mut d = Decorrelator::new(split);
        let (mut out_hybrid, mut out_subbands) = (hybrid.clone(), subbands.clone());
        d.slots(&hybrid, &subbands, &mut out_hybrid, &mut out_subbands);
        for _ in 0..100 {
            d.slots(
                &quiet_hybrid,
                &quiet_subbands,
                &mut out_hybrid,
                &mut out_subbands,
            );
        }
        let links = d.channels.iter().flat_map(|c| c.links.iter().flatten());
        let transients = d
            .transients
            .iter()
            .flat_map(|t| [t.peak, t.excess, t.smooth]);
        let states: Vec<f32> = links.flat_map(|c| [c.re, c.im]).chain(transients).collect();
        let left = states.iter().filter(|x| **x != 0.0).count();
        assert_eq!(left, 0, "{split:?}: {left} of {} not 0", states.len());
    }
}
