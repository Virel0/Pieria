use super::*;
use crate::Decoder;
use pieria_headers::aac::parse_adts;

/// The core's output: `sbr-qmf-core.aac`'s eight frames, decoded as AAC LC.
fn core() -> Vec<f32> {
    let data = include_bytes!("../../../tests/files/sbr-qmf-core.aac");
    let mut decoder = Decoder::from_adts(&parse_adts(data).unwrap()).unwrap();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (block, used) = decoder.decode_adts(&data[at..]).unwrap();
        out.extend_from_slice(block.channel(0).unwrap());
        at += used;
    }
    out
}

/// Both banks with all 32 of the core's subbands passed and the 32 above empty: what ffmpeg
/// gives for frames without SBR data after one with, frames 4 and 5 of
/// `sbr-qmf-ffmpeg.f32`, which `sbr_qmf_measure.py` wrote.
#[test]
fn the_low_band_matches_ffmpeg() {
    let x = core();
    assert_eq!(x.len(), 8 * 1024);
    let want: Vec<f32> = include_bytes!("../../../tests/files/sbr-qmf-ffmpeg.f32")
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let mut analysis = Analysis::new();
    let mut synthesis = Synthesis::new();
    let mut low = [[Complex::default(); LOW]; SLOTS];
    let mut all = [[Complex::default(); SUBBANDS]; SLOTS];
    let mut out = vec![0.0f32; 2048];
    let mut largest = 0.0f32;
    let mut peak = 0.0f32;
    for (f, frame) in x.chunks(1024).enumerate().take(6) {
        analysis.frame(frame, &mut low);
        for (to, from) in all.iter_mut().zip(&low) {
            to[..LOW].copy_from_slice(from);
        }
        synthesis.frame(&all, &mut out);
        if f >= 4 {
            for (a, b) in out.iter().zip(&want[(f - 4) * 2048..]) {
                largest = largest.max((a - b).abs());
                peak = peak.max(b.abs());
            }
        }
    }
    assert!(peak > 1e-3, "{peak}");
    assert!(
        largest < 1e-8,
        "largest difference {largest} of a peak {peak}"
    );
}

/// Marsaglia's xorshift, as uniform values in [-1, 1).
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / 2_147_483_648.0) - 1.0
    }
}

/// The largest difference between `got` and `want`, over the largest magnitude in `want`.
fn relative(got: &[f32], want: &[f32]) -> f32 {
    assert_eq!(got.len(), want.len());
    let peak = want.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let largest = got
        .iter()
        .zip(want)
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(peak > 0.0);
    largest / peak
}

fn parts(slots: &[[Complex; LOW]]) -> Vec<f32> {
    slots.iter().flatten().flat_map(|c| [c.re, c.im]).collect()
}

/// Differences from rounding only: a millionth of the peak.
const ROUNDING: f32 = 1e-6;

/// The FFT analysis gives the plain sums' subbands, all 38 slots, over frames of noise at
/// three levels, the history carried from frame to frame.
#[test]
fn analysis_matches_the_plain_sums() {
    let mut noise = Noise(0x2545_f491);
    let mut fast = Analysis::new();
    let mut plain = direct::Analysis::new();
    let mut worst = 0.0f32;
    for f in 0..24 {
        let level = [1.0, 1e-3, 3e4][f % 3];
        let core: Vec<f32> = (0..1024).map(|_| level * noise.next()).collect();
        let mut got = [[Complex::default(); LOW]; MAX_SLOTS];
        let mut want = [[Complex::default(); LOW]; MAX_SLOTS];
        fast.frame(&core, &mut got);
        plain.frame(&core, &mut want);
        worst = worst.max(relative(&parts(&got), &parts(&want)));
    }
    assert!(worst < ROUNDING, "{worst}");
}

/// The FFT synthesis gives the plain sums' samples over slots of noise at three levels.
#[test]
fn synthesis_matches_the_plain_sums() {
    let mut noise = Noise(0x9e37_79b9);
    let mut fast = Synthesis::new();
    let mut plain = direct::Synthesis::new();
    let mut worst = 0.0f32;
    for f in 0..24 {
        let level = [1.0, 1e-3, 3e4][f % 3];
        let mut slots = [[Complex::default(); SUBBANDS]; SLOTS];
        for x in slots.iter_mut().flatten() {
            *x = Complex {
                re: level * noise.next(),
                im: level * noise.next(),
            };
        }
        let (mut got, mut want) = (vec![0.0f32; 2048], vec![0.0f32; 2048]);
        fast.frame(&slots, &mut got);
        plain.frame(&slots, &mut want);
        worst = worst.max(relative(&got, &want));
    }
    assert!(worst < ROUNDING, "{worst}");
}

/// Both banks on the core's eight frames, the 32 subbands copied into the 32 above as the
/// high band, give what the plain sums give.
#[test]
fn both_banks_match_the_plain_sums_on_the_core() {
    let x = core();
    let (mut analysis, mut synthesis) = (Analysis::new(), Synthesis::new());
    let (mut plain_analysis, mut plain_synthesis) =
        (direct::Analysis::new(), direct::Synthesis::new());
    let mut low = [[Complex::default(); LOW]; SLOTS];
    let mut all = [[Complex::default(); SUBBANDS]; SLOTS];
    let (mut got, mut want) = (Vec::new(), Vec::new());
    for frame in x.chunks(1024) {
        for (bank, out) in [(true, &mut got), (false, &mut want)] {
            if bank {
                analysis.frame(frame, &mut low);
            } else {
                plain_analysis.frame(frame, &mut low);
            }
            for (to, from) in all.iter_mut().zip(&low) {
                to[..LOW].copy_from_slice(from);
                to[LOW..].copy_from_slice(from);
            }
            let mut samples = vec![0.0f32; 2048];
            if bank {
                synthesis.frame(&all, &mut samples);
            } else {
                plain_synthesis.frame(&all, &mut samples);
            }
            out.extend_from_slice(&samples);
        }
    }
    let worst = relative(&got, &want);
    assert!(worst < ROUNDING, "{worst}");
}

/// Marsaglia's xorshift as a value in [-1, 1) mostly, now and then one of the values arithmetic
/// treats apart: zeros of both signs, the smallest and largest floats, infinities and not a
/// number.
fn odd(noise: &mut Noise) -> f32 {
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
    let v = noise.next();
    let pick = (v.to_bits() >> 8) % 64;
    match pick {
        0..8 => ODD[pick as usize],
        8..12 => v * 1e-30,
        _ => v,
    }
}

/// The same bits, or both not a number (`docs/decisions/simd.md`).
fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

/// Both banks' modulation gives the bits it gave when each value was turned and placed in the
/// FFT's input one at a time, over noise and values arithmetic treats apart.
#[test]
fn modulation_gives_the_bits_it_gave() {
    let mut noise = Noise(0x1234_5678);
    let analysis = Analysis::new();
    let synthesis = Synthesis::new();
    for round in 0..2000 {
        let level = [1.0, 1e-3, 3e4, 1e-20][round % 4];
        let folded: [f32; 64] = std::array::from_fn(|_| level * odd(&mut noise));
        let (mut got, mut want) = ([Complex::default(); LOW], [Complex::default(); LOW]);
        analysis.modulate(&folded, &mut got);
        before::analysis(&folded, &mut want);
        for (g, w) in got.iter().zip(&want) {
            assert!(same(g.re, w.re) && same(g.im, w.im), "{g:?} {w:?}");
        }
        let slot: [Complex; SUBBANDS] = std::array::from_fn(|_| Complex {
            re: level * odd(&mut noise),
            im: level * odd(&mut noise),
        });
        let (mut got, mut want) = ([0.0f32; PERIOD], [0.0f32; PERIOD]);
        let turns = (&synthesis.pre, &synthesis.post);
        modulate(&synthesis.fft, turns, &synthesis.order, &slot, &mut got);
        before::synthesis(&slot, &mut want);
        for (g, w) in got.iter().zip(&want) {
            assert!(same(*g, *w), "{g} {w}");
        }
    }
}
