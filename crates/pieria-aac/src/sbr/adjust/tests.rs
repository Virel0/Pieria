use super::*;
use crate::Decoder;
use crate::sbr::qmf::SLOTS;
use crate::sbr::qmf::{Analysis, LOW, Synthesis};
use crate::sbr::{BandSettings, MAX_BANDS};
use pieria_headers::aac::parse_adts;

fn settings(start: u8, stop: u8, crossover: u8, frequency_scale: u8, alter: bool) -> BandSettings {
    BandSettings {
        start,
        stop,
        crossover,
        frequency_scale,
        alter_scale: alter,
        noise_bands: 0,
    }
}

/// Every limiter table in `limiters.txt`, whose gains `sbr_adjust_measure.py` read from
/// ffmpeg and found to fit these edges.
#[test]
fn every_measured_limiter_table() {
    let mut count = 0;
    for line in include_str!("limiters.txt").lines() {
        if line.starts_with('#') {
            continue;
        }
        let (head, list) = line.split_once(':').unwrap();
        let f: Vec<u8> = head.split(' ').map(|v| v.parse().unwrap()).collect();
        let want: Vec<u8> = list
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let rate = usize::from(f[0]);
        let bands = Bands::new(rate, &settings(f[1], f[2], f[3], f[4], f[5] == 1)).unwrap();
        let patches = Patches::new(rate, &bands).unwrap();
        let got = Limiter::new(&bands, &patches, f[6]);
        assert_eq!(got.edges(), want.as_slice(), "{line}");
        count += 1;
    }
    assert!(count > 1000, "{count}");
}

/// limiter_bands 0: one band over the range.
#[test]
fn one_limiter_band() {
    let bands = Bands::new(6, &settings(8, 8, 0, 2, true)).unwrap();
    let patches = Patches::new(6, &bands).unwrap();
    assert_eq!(Limiter::new(&bands, &patches, 0).edges(), [16, 41]);
    assert_eq!(
        Limiter::new(&bands, &patches, 2).edges(),
        [16, 20, 24, 30, 41]
    );
}

#[test]
fn envelope_energies() {
    assert_eq!(envelope_energy(28, false), (-17.0f32).exp2());
    assert_eq!(envelope_energy(14, true), (-17.0f32).exp2());
}

/// The test streams' envelope values, in 3 dB steps, as `sbr_adjust_measure.py` wrote them.
fn value(frame: usize, envelope: usize, band: usize) -> u8 {
    (8 + (3 * band + 5 * envelope + 7 * frame) % 9) as u8
}

/// The noise floors of the second test stream, as `sbr_floor_measure.py` wrote them.
fn floor(frame: usize, envelope: usize, band: usize) -> u8 {
    ((2 * band + 5 * envelope + 3 * frame) % 11) as u8
}

/// A test stream's SBR data, as the measuring scripts wrote it, at a 24000 Hz core, start 8,
/// stop 8, two limiter bands an octave, gains held to -3 dB, smoothing on.
struct Stream {
    /// ffmpeg's output for frames `from` and `from + 1`.
    want: &'static [u8],
    from: usize,
    noise_bands: u8,
    /// One envelope a frame (in 1.5 dB steps), or two (in 3 dB steps).
    envelopes: usize,
    high_resolution: bool,
    /// The envelope value by frame, envelope and band.
    value: fn(usize, usize, usize) -> u8,
    /// The noise floor by frame, noise envelope and noise band.
    floor: fn(usize, usize, usize) -> u8,
    /// Whether a high-resolution band holds a sinusoid, by frame and band.
    sine: fn(usize, usize) -> bool,
}

/// Runs the cores of `sbr-qmf-core.aac` through SBR with the stream's data; returns the
/// largest difference from ffmpeg's output and its peak.
fn against_ffmpeg(stream: &Stream) -> (f32, f32) {
    let data = include_bytes!("../../../tests/files/sbr-qmf-core.aac");
    let mut decoder = Decoder::from_adts(&parse_adts(data).unwrap()).unwrap();
    let mut core = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (block, used) = decoder.decode_adts(&data[at..]).unwrap();
        core.extend_from_slice(block.channel(0).unwrap());
        at += used;
    }
    let want: Vec<f32> = stream
        .want
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let mut chosen = settings(8, 8, 0, 2, true);
    chosen.noise_bands = stream.noise_bands;
    let bands = Bands::new(6, &chosen).unwrap();
    let patches = Patches::new(6, &bands).unwrap();
    let mut adjuster = Adjuster::new(
        &bands,
        &patches,
        AdjustSettings {
            limiter_bands: 2,
            limiter_gains: 0,
            interpolation: true,
            smoothing: true,
        },
    );
    let (kx, k2) = (bands.first(), bands.end());
    let edges = if stream.high_resolution {
        bands.high()
    } else {
        bands.low()
    };
    let n = stream.envelopes;
    let mut analysis = Analysis::new();
    let mut synthesis = Synthesis::new();
    let mut low = [[Complex::default(); LOW]; SLOTS];
    let mut all = [[Complex::default(); SUBBANDS]; SLOTS];
    let mut out = vec![0.0f32; 2048];
    let (mut largest, mut peak) = (0.0f32, 0.0f32);
    for (f, frame) in core.chunks(1024).enumerate().take(6) {
        analysis.frame(frame, &mut low);
        for (to, from) in all.iter_mut().zip(&low) {
            *to = [Complex::default(); SUBBANDS];
            to[..usize::from(kx)].copy_from_slice(&from[..usize::from(kx)]);
            for t in kx..k2 {
                if let Some(s) = patches.source(t) {
                    to[usize::from(t)] = from[usize::from(s)];
                }
            }
        }
        let energies: Vec<Vec<f32>> = (0..n)
            .map(|e| {
                (0..edges.len() - 1)
                    .map(|b| envelope_energy((stream.value)(f, e, b), n > 1))
                    .collect()
            })
            .collect();
        let ratios: Vec<Vec<f32>> = (0..n)
            .map(|e| {
                (0..bands.noise().len() - 1)
                    .map(|b| noise_ratio((stream.floor)(f, e, b)))
                    .collect()
            })
            .collect();
        let sines: Vec<bool> = (0..bands.high().len() - 1)
            .map(|b| (stream.sine)(f, b))
            .collect();
        let envelopes: Vec<Envelope> = (0..n)
            .map(|e| Envelope {
                slots: 32 * e / n..32 * (e + 1) / n,
                high_resolution: stream.high_resolution,
                energies: &energies[e],
                noise: &ratios[e],
                sinusoids: &sines,
                transient: false,
            })
            .collect();
        adjuster.frame(&mut all, &envelopes);
        synthesis.frame(&all, &mut out);
        if (stream.from..stream.from + 2).contains(&f) {
            for (a, b) in out.iter().zip(&want[(f - stream.from) * 2048..]) {
                largest = largest.max((a - b).abs());
                peak = peak.max(b.abs());
            }
        }
    }
    (largest, peak)
}

/// `sbr-adjust-ffmpeg.f32`: one noise band, noise floors of 30, the least noise there is.
#[test]
fn a_frame_matches_ffmpeg() {
    let (largest, peak) = against_ffmpeg(&Stream {
        want: include_bytes!("../../../tests/files/sbr-adjust-ffmpeg.f32"),
        from: 4,
        noise_bands: 0,
        envelopes: 2,
        high_resolution: true,
        value,
        floor: |_, _, _| 30,
        sine: |_, _| false,
    });
    assert!(peak > 5e-3, "{peak}");
    assert!(
        largest < 1e-5 * peak,
        "largest difference {largest} of a peak {peak}"
    );
}

/// `sbr-noise-ffmpeg.f32`: the stream's first two frames, where the noise table and the
/// smoothing start, with noise bands 2 an octave (three here) and noise floors from 0 to 10,
/// so that noise is most of some bands and little of others.
#[test]
fn noise_matches_ffmpeg() {
    let (largest, peak) = against_ffmpeg(&Stream {
        want: include_bytes!("../../../tests/files/sbr-noise-ffmpeg.f32"),
        from: 0,
        noise_bands: 2,
        envelopes: 2,
        high_resolution: true,
        value,
        floor,
        sine: |_, _| false,
    });
    assert!(peak > 5e-3, "{peak}");
    assert!(
        largest < 1e-5 * peak,
        "largest difference {largest} of a peak {peak}"
    );
}

/// `sbr-sine-ffmpeg.f32`: one envelope a frame across the low-resolution bands, noise floors
/// from 0 to 10 and sinusoids moving from band to band, frames 4 and 5, as
/// `sbr_sine_measure.py` wrote them.
#[test]
fn sinusoids_match_ffmpeg() {
    let (largest, peak) = against_ffmpeg(&Stream {
        want: include_bytes!("../../../tests/files/sbr-sine-ffmpeg.f32"),
        from: 4,
        noise_bands: 2,
        envelopes: 1,
        high_resolution: false,
        value: |f, _, b| (30 + (5 * b + 3 * f) % 13) as u8,
        floor: |f, _, b| floor(f, 0, b),
        sine: |f, b| (b + f) % 4 == 0,
    });
    assert!(peak > 5e-3, "{peak}");
    assert!(
        largest < 1e-5 * peak,
        "largest difference {largest} of a peak {peak}"
    );
}

#[test]
fn noise_ratios() {
    assert_eq!(noise_ratio(6), 1.0);
    assert_eq!(noise_ratio(0), 64.0);
    assert_eq!(noise_ratio(30), (-24.0f32).exp2());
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

    fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n
    }

    /// A value in [-1, 1) mostly, now and then one arithmetic treats apart: zeros of both
    /// signs, the smallest and largest floats, infinities and not a number.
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

    /// A level an envelope might ask: a power of two most of the time, else an odd value.
    fn level(&mut self) -> f32 {
        if self.below(16) == 0 {
            self.value().abs()
        } else {
            (self.below(40) as f32 - 30.0).exp2()
        }
    }
}

/// The same bits, or both not a number (`docs/decisions/simd.md`).
fn same(a: Complex, b: Complex) -> bool {
    let one = |x: f32, y: f32| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan());
    one(a.re, b.re) && one(a.im, b.im)
}

/// A frame's random envelopes.
struct Grid {
    borders: Vec<usize>,
    high_resolution: Vec<bool>,
    energies: Vec<Vec<f32>>,
    ratios: Vec<Vec<f32>>,
    /// Each envelope's sinusoid flags, empty for some.
    sines: Vec<Vec<bool>>,
    transient: usize,
}

impl Grid {
    /// From 0 to 4 up to 32 to 38, in up to 5 envelopes, maybe one of them a transient.
    fn new(noise: &mut Noise) -> Self {
        let count = 1 + noise.below(5);
        let mut borders = vec![noise.below(5)];
        for e in 0..count {
            let left = count - e;
            let at = *borders.last().unwrap();
            let end = 32 + noise.below(7);
            let next = if left == 1 {
                end
            } else {
                (at + 1 + noise.below(8)).min(end - left + 1)
            };
            borders.push(next.max(at + 1));
        }
        let mut each = |f: &mut dyn FnMut(&mut Noise) -> f32| -> Vec<Vec<f32>> {
            (0..count)
                .map(|_| (0..MAX_BANDS).map(|_| f(noise)).collect())
                .collect()
        };
        let energies = each(&mut Noise::level);
        let ratios = each(&mut Noise::level);
        let sines = (0..count)
            .map(|_| {
                let none = noise.below(3) == 0;
                (0..MAX_BANDS)
                    .map(|_| noise.below(6) == 0)
                    .filter(|_| !none)
                    .collect()
            })
            .collect();
        Self {
            high_resolution: (0..count).map(|_| noise.below(2) == 1).collect(),
            borders,
            energies,
            ratios,
            sines,
            transient: noise.below(count + 1),
        }
    }

    fn envelopes(&self) -> Vec<Envelope<'_>> {
        (0..self.energies.len())
            .map(|e| Envelope {
                slots: self.borders[e]..self.borders[e + 1],
                high_resolution: self.high_resolution[e],
                energies: &self.energies[e],
                noise: &self.ratios[e],
                sinusoids: &self.sines[e],
                transient: e == self.transient,
            })
            .collect()
    }
}

/// The adjustment gives the bits it gave before it was made to vectorize, frame after frame,
/// over every gain setting, envelopes of every kind, transients and sinusoids, levels and
/// slots holding values arithmetic treats apart, and a change of bands carried over.
#[test]
fn the_adjustment_gives_the_bits_it_gave() {
    let mut noise = Noise(0x2545_f491);
    let mut frames = 0;
    for case in 0..400 {
        let rate = [3, 4, 6, 8][case % 4];
        let pick = |n: &mut Noise| {
            settings(
                n.below(16) as u8,
                n.below(16) as u8,
                n.below(3) as u8,
                n.below(4) as u8,
                n.below(2) == 1,
            )
        };
        let (Ok(bands), Ok(other)) = (
            Bands::new(rate, &pick(&mut noise)),
            Bands::new(rate, &pick(&mut noise)),
        ) else {
            continue;
        };
        let (Ok(patches), Ok(other_patches)) =
            (Patches::new(rate, &bands), Patches::new(rate, &other))
        else {
            continue;
        };
        let gain_settings = |n: &mut Noise| AdjustSettings {
            limiter_bands: n.below(4) as u8,
            limiter_gains: n.below(4) as u8,
            interpolation: n.below(2) == 1,
            smoothing: n.below(2) == 1,
        };
        let first = gain_settings(&mut noise);
        let mut got = Adjuster::new(&bands, &patches, first);
        let mut want = before::Adjuster::new(&bands, &patches, first);
        for frame in 0..8 {
            if frame == 4 {
                // A new header: the same bands with other gain settings, or other bands.
                let next = gain_settings(&mut noise);
                if noise.below(2) == 0 {
                    got.set_settings(&patches, next);
                    want.set_settings(&patches, next);
                } else {
                    let (mut g, mut w) = (
                        Adjuster::new(&other, &other_patches, next),
                        before::Adjuster::new(&other, &other_patches, next),
                    );
                    g.continue_from(&got);
                    w.continue_from(&want);
                    (got, want) = (g, w);
                }
            }
            let grid = Grid::new(&mut noise);
            let envelopes = grid.envelopes();
            let level = [1.0, 1e-3, 3e4, 1e-20][frame % 4];
            let mut slots = [[Complex::default(); SUBBANDS]; MAX_SLOTS];
            for x in slots.iter_mut().flatten() {
                *x = Complex {
                    re: level * noise.value(),
                    im: level * noise.value(),
                };
            }
            // Now and then fewer slots than the envelopes reach.
            let end = grid.borders.last().unwrap() - noise.below(4) / 3 * noise.below(8);
            let mut theirs = slots;
            got.frame(&mut slots[..end], &envelopes);
            want.frame(&mut theirs[..end], &envelopes);
            for (g, w) in slots.iter().flatten().zip(theirs.iter().flatten()) {
                assert!(same(*g, *w), "case {case} frame {frame}: {g:?} {w:?}");
            }
            frames += 1;
        }
    }
    assert!(frames > 1000, "{frames}");
}

/// The tables give the bits `exp2` gives for every value.
#[test]
fn the_power_tables_hold_what_exp2_gives() {
    let powers = Powers::get();
    for v in 0..=255u8 {
        for three_db in [false, true] {
            let want = envelope_energy(v, three_db);
            assert_eq!(powers.energy(v, three_db).to_bits(), want.to_bits(), "{v}");
        }
        assert_eq!(powers.ratio(v).to_bits(), noise_ratio(v).to_bits(), "{v}");
    }
}
