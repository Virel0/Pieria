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

/// `Decorrelator::slots` as it was written slot by slot before the lanes: each slot every
/// channel's input and power, the transient gains, then each channel's step. The lanes must
/// give its bits.
fn slot_by_slot(
    d: &mut Decorrelator,
    hybrid: &[[Complex; MAX_HYBRID]],
    subbands: &[[Complex; SUBBANDS]],
    out_hybrid: &mut [[Complex; MAX_HYBRID]],
    out_subbands: &mut [[Complex; SUBBANDS]],
) {
    let slots = hybrid.iter().zip(subbands);
    for ((h, s), (oh, os)) in slots.zip(out_hybrid.iter_mut().zip(out_subbands.iter_mut())) {
        *oh = [Complex::default(); MAX_HYBRID];
        *os = [Complex::default(); SUBBANDS];
        let mut inputs = [Complex::default(); MAX_CHANNELS];
        let mut power = [0.0f32; MAX_BANDS];
        for (c, x) in d.channels.iter().zip(&mut inputs) {
            *x = input(c.source, h, s);
            power[c.band] += x.re * x.re + x.im * x.im;
        }
        let mut gains = [1.0f32; MAX_BANDS];
        for ((g, t), &p) in gains.iter_mut().zip(&mut d.transients).zip(&power) {
            *g = t.gain(p);
        }
        for (c, &x) in d.channels.iter_mut().zip(&inputs) {
            let y = c.step(x, d.slot);
            let g = gains[c.band];
            let target = match c.source {
                Source::Hybrid(j, _) => &mut oh[j],
                Source::Subband(k) => &mut os[k],
            };
            *target = Complex {
                re: g * y.re,
                im: g * y.im,
            };
        }
        d.slot = d.slot.wrapping_add(1);
    }
    for c in d
        .channels
        .iter_mut()
        .flat_map(|c| c.links.iter_mut().flatten())
    {
        c.re = if c.re.is_subnormal() { 0.0 } else { c.re };
        c.im = if c.im.is_subnormal() { 0.0 } else { c.im };
    }
}

/// The same value, any NaN equal to any NaN (`docs/decisions/simd.md`).
fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

/// Every value a decorrelator keeps.
fn state(d: &Decorrelator) -> Vec<f32> {
    let channels = d
        .channels
        .iter()
        .flat_map(|c| c.history.iter().chain(c.links.iter().flatten()));
    let transients = d
        .transients
        .iter()
        .flat_map(|t| [t.peak, t.excess, t.smooth]);
    channels
        .flat_map(|c| [c.re, c.im])
        .chain(transients)
        .collect()
}

/// Over calls of every length around the lanes' 32 slots, moves between the splits, and
/// inputs with zeros, subnormals, huge values, infinities and NaNs among them, the lanes give
/// the bits the slot-by-slot decorrelator gives, outputs and state.
#[test]
fn lanes_match_slot_by_slot() {
    let mut seed = 12345u32;
    let mut next = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed
    };
    let other = |s| match s {
        Split::Twenty => Split::ThirtyFour,
        Split::ThirtyFour => Split::Twenty,
    };
    let lengths = [32, 32, 0, 1, 31, 33, 64, 70, 13, 32, 5, 32];
    for case in 0..48 {
        let mut split = [Split::Twenty, Split::ThirtyFour][case % 2];
        let mut lanes = Decorrelator::new(split);
        let mut reference = lanes.clone();
        let special = case % 3;
        // Inputs near the smallest normal values, so the states pass through subnormals.
        let scale = [1.0, 1e-37][case / 2 % 2];
        for (frame, &len) in lengths.iter().cycle().take(40).enumerate() {
            // Sometimes twice in a row: a link rescaled into a subnormal can then reach a
            // delayed channel unflushed.
            for _ in 0..[0, 0, 0, 1, 2][next() as usize % 5] {
                split = other(split);
                lanes.resplit(split);
                reference.resplit(split);
            }
            let mut value = || {
                let r = next();
                let x = (r >> 8) as f32 / (1 << 23) as f32 - 1.0;
                match (special, r % 64) {
                    (1, 0) => f32::from_bits(r >> 9),
                    (1, 1) => -0.0,
                    (1, 2) => 0.0,
                    (2, 0) => f32::INFINITY,
                    (2, 1) => f32::NAN,
                    (2, 2) => 1e30,
                    _ => x * scale,
                }
            };
            let mut hybrid = vec![[Complex::default(); MAX_HYBRID]; len];
            let mut subbands = vec![[Complex::default(); SUBBANDS]; len];
            let values = hybrid.iter_mut().flatten();
            for c in values.chain(subbands.iter_mut().flatten()) {
                *c = Complex {
                    re: value(),
                    im: value(),
                };
            }
            let mut out = (hybrid.clone(), subbands.clone());
            let mut expected = (hybrid.clone(), subbands.clone());
            lanes.slots(&hybrid, &subbands, &mut out.0, &mut out.1);
            slot_by_slot(
                &mut reference,
                &hybrid,
                &subbands,
                &mut expected.0,
                &mut expected.1,
            );
            let got = out.0.iter().flatten().chain(out.1.iter().flatten());
            let want = expected
                .0
                .iter()
                .flatten()
                .chain(expected.1.iter().flatten());
            for (i, (a, b)) in got.zip(want).enumerate() {
                assert!(
                    same(a.re, b.re) && same(a.im, b.im),
                    "case {case} frame {frame} value {i}: {a:?} against {b:?}"
                );
            }
            assert_eq!(lanes.slot, reference.slot);
            for (i, (a, b)) in state(&lanes).iter().zip(&state(&reference)).enumerate() {
                assert!(
                    same(*a, *b),
                    "case {case} frame {frame} state {i}: {a} against {b}"
                );
            }
        }
    }
}

/// `flush` zeroes exactly what `f32::is_subnormal` calls subnormal and keeps everything else
/// as it is, over every bit pattern near the edges and a spread of the rest.
#[test]
fn flush_zeroes_exactly_the_subnormals() {
    let edges = [
        0u32,
        1,
        2,
        0x007f_fffe,
        0x007f_ffff,
        0x0080_0000,
        0x0080_0001,
        0x7f80_0000,
    ];
    let near = edges.iter().flat_map(|&e| [e, e | 0x8000_0000]);
    for bits in near.chain((0..u32::MAX).step_by(4099)) {
        let x = f32::from_bits(bits);
        let want = if x.is_subnormal() { 0.0 } else { x };
        assert_eq!(flush(x).to_bits(), want.to_bits(), "{bits:#010x}");
    }
}
