use super::*;
use crate::Decoder;
use crate::bits::Bits;
use crate::ps::Reader;
use crate::sbr::qmf::{SLOTS, SUBBANDS, Synthesis};
use crate::sbr::{parametric_stereo, read as read_sbr, subbands};
use pieria_headers::aac::{SAMPLE_RATES, parse_adts};

/// A deterministic spread of complex values.
fn noise(n: usize) -> Vec<[Complex; MAX_SPLIT]> {
    let mut seed = 12345u32;
    let mut next = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
    };
    (0..n)
        .map(|_| {
            let mut slot = [Complex::default(); MAX_SPLIT];
            for x in &mut slot {
                *x = Complex {
                    re: next(),
                    im: next(),
                };
            }
            slot
        })
        .collect()
}

/// Splitting and joining gives the subbands back, slot for slot, in both splits.
#[test]
fn joining_undoes_splitting() {
    for split in [Split::Twenty, Split::ThirtyFour] {
        let hybrid = Hybrid::new(split);
        let low = noise(32 + 2 * REACH);
        let mut bands = vec![[Complex::default(); MAX_HYBRID]; 32];
        hybrid.analysis(&low, &mut bands);
        for (l, slot) in bands.iter().enumerate() {
            let back = hybrid.synthesis(slot);
            for k in 0..split.subbands() {
                let want = low[l + REACH][k];
                assert!((back[k].re - want.re).abs() < 1e-6, "{split:?} {l} {k}");
                assert!((back[k].im - want.im).abs() < 1e-6, "{split:?} {l} {k}");
            }
        }
    }
    assert_eq!(Split::Twenty.hybrid_bands(), 12);
    assert_eq!(Split::ThirtyFour.hybrid_bands(), 32);
}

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

/// The IID values of the first envelope of a stream's last frame, and its band count.
fn iid(data: &[u8]) -> (Vec<i8>, usize) {
    let first = parse_adts(data).unwrap();
    let mut decoder = Decoder::from_adts(&first).unwrap();
    let rate = SAMPLE_RATES
        .iter()
        .position(|&r| r == first.sample_rate)
        .unwrap();
    let (mut setup, mut reader, mut last) = (None, Reader::new(), None);
    let mut at = 0;
    while at < data.len() {
        let h = parse_adts(&data[at..]).unwrap();
        decoder
            .read_frame(&mut Bits::new(
                &data[at + h.header_size..at + h.frame_length],
            ))
            .unwrap();
        for fill in decoder.sbr_data() {
            let bytes = &fill.bytes[..fill.len];
            let p = read_sbr(bytes, fill.pair, rate, &mut setup).unwrap();
            let (start, len) = parametric_stereo(bytes, &p).unwrap();
            last = Some(reader.read(bytes, start, len).unwrap());
        }
        at += h.frame_length;
    }
    let f = last.unwrap();
    (f.values[0].iid[..f.iid_bands()].to_vec(), f.iid_bands())
}

/// Each channel's gain for an IID value, as ps_hybrid_measure.py measured them.
fn gain(value: i8, channel: usize) -> f32 {
    let text = include_str!("../../../tests/files/ps-hybrid-gains.txt");
    let line = text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .find(|l| l.split(' ').next() == Some(&value.to_string()))
        .unwrap();
    line.split(' ').nth(1 + channel).unwrap().parse().unwrap()
}

/// Each channel of a stream of IID alone, made from the mono SBR decode: the split subbands
/// split, every hybrid band and every other subband scaled by its band's gain, the split
/// subbands joined and the whole synthesized. Interleaved, over the frames compared.
fn stereo(mono: &[u8], ps: &[u8], frames: std::ops::Range<usize>) -> Vec<f32> {
    let z = mono_subbands(mono);
    let (values, bands) = iid(ps);
    let hybrid = Hybrid::new(Split::for_bands(bands));
    let n = hybrid.split().subbands();
    let mut channels = vec![Vec::new(); 2];
    for (c, out) in channels.iter_mut().enumerate() {
        let g = |b: usize| gain(values[b], c);
        let mut synthesis = Synthesis::new();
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
            let mut bands_out = vec![[Complex::default(); MAX_HYBRID]; SLOTS];
            hybrid.analysis(&low, &mut bands_out);
            let mut slots = z[f];
            for (slot, hb) in slots.iter_mut().zip(&bands_out) {
                let mut scaled = *hb;
                for (j, x) in scaled
                    .iter_mut()
                    .enumerate()
                    .take(hybrid.split().hybrid_bands())
                {
                    let gj = g(hybrid_band(bands, j));
                    x.re *= gj;
                    x.im *= gj;
                }
                slot[..n].copy_from_slice(&hybrid.synthesis(&scaled)[..n]);
                for (k, x) in slot.iter_mut().enumerate().skip(n) {
                    let gk = g(subband_band(bands, k));
                    x.re *= gk;
                    x.im *= gk;
                }
            }
            let mut pcm = vec![0.0f32; SUBBANDS * SLOTS];
            synthesis.frame(&slots, &mut pcm);
            out.push(pcm);
        }
    }
    let mut interleaved = Vec::new();
    for f in frames {
        for (l, r) in channels[0][f].iter().zip(&channels[1][f]) {
            interleaved.push(*l);
            interleaved.push(*r);
        }
    }
    interleaved
}

/// Every sample within this share of ffmpeg's peak: the streams measured 3.8e-7 at most.
const BOUND: f32 = 1e-6;

/// Frames 2 to 4 of each stream, after parametric stereo's start, against ffmpeg's.
fn against_ffmpeg(ps: &[u8], ffmpeg: &[u8]) {
    let mono = include_bytes!("../../../tests/files/ps-hybrid-mono.aac");
    let ours = stereo(mono, ps, 2..5);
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
    against_ffmpeg(
        include_bytes!("../../../tests/files/ps-hybrid-10.aac"),
        include_bytes!("../../../tests/files/ps-hybrid-10-ffmpeg.f32"),
    );
}

#[test]
fn twenty_bands_match_ffmpeg() {
    against_ffmpeg(
        include_bytes!("../../../tests/files/ps-hybrid-20.aac"),
        include_bytes!("../../../tests/files/ps-hybrid-20-ffmpeg.f32"),
    );
}

#[test]
fn thirty_four_bands_match_ffmpeg() {
    against_ffmpeg(
        include_bytes!("../../../tests/files/ps-hybrid-34.aac"),
        include_bytes!("../../../tests/files/ps-hybrid-34-ffmpeg.f32"),
    );
}
