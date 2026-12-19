//! Randomized runs of LPC code sets, and the measurement of the audibility bound over them
//! against decodes by builds of ffmpeg (`docs/observations/dts-lbr.md`, "The audibility bound").
//! Both tests are ignored, as they need those decodes: see [`measure_runs`].

use super::low::plain;
use super::lpc::{PROFILE, whole};
use super::noise::grid;
use super::samples::Digits;
use super::writer::chunk;
use super::{FIVE_ONE, frame};
use crate::lbr::residual::drift_of;
use crate::lbr::{AUDIBLE, CARRY, LbrDecoder, QUIET, ROUNDING};

/// A set of runs: its seed, how many runs, and their kind.
const SETS: [(u64, u64, Kind); 5] = [
    (1, 1600, Kind::Mixed),
    (2, 1600, Kind::Mixed),
    (3, 1600, Kind::Mixed),
    (4, 400, Kind::Long),
    (5, 1500, Kind::Loud),
];

/// What a set's runs hold. `Mixed`: 12 frames, an eighth of the runs each of one set of drift
/// 2e-7 to 1.2e-6 in subband 2 and in subbands 0 and 1, the same after 3 frames of a set of 1e-6
/// to 1e-3, sets of any drift up to 100 held 1 to 4 frames at a level of 5 to 55 (subband 2,
/// subbands 0 and 1, both), and a set under 8e-7 new in each frame for both at a level of 20 to
/// 49. `Long`: 40 frames, sets of any drift held 4 to 20 frames. `Loud`: 12 frames, sets of any
/// drift held 1 to 4 frames, the filtered subbands at a level of 25 to 55 over noise at level 8.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Mixed,
    Long,
    Loud,
}

/// The factors on the spread the measurement tries, [`CARRY`] among them.
const FACTORS: [f64; 6] = [1.0, 4.0, 16.0, 32.0, 64.0, 128.0];

/// A xorshift generator, so that the runs are the same everywhere.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let mut rng = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..8 {
            rng.next();
        }
        rng
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }

    /// A code set whose drift estimate is from `low` to `high`: 8 codes drawn from a range of
    /// codes drawn first, until one fits.
    fn pick(&mut self, low: f64, high: f64) -> [u32; 8] {
        loop {
            let (a, b) = (self.below(16), self.below(16));
            let (first, last) = (a.min(b), a.max(b));
            let mut codes = [8u32; 8];
            for c in &mut codes {
                *c = (first + self.below(last - first + 1)) as u32;
            }
            let drift = drift_of(&codes.map(|c| c as u8));
            if low <= drift && drift <= high {
                return codes;
            }
        }
    }
}

/// One frame: grid 1 flat at `level` (at 8 but for subband 2's band where `quiet`), subband 2's
/// codes and samples where `second` is given, and those of subbands 0 and 1 at `level` where
/// `low` is.
fn one(
    level: u32,
    quiet: bool,
    second: Option<[u32; 8]>,
    low: Option<[u32; 8]>,
    d: &mut Digits,
) -> Vec<u8> {
    const FLAT: &[(u32, i32)] = &[(7, 0)];
    let mut bands = [(if quiet { 8 } else { level }, FLAT); 9];
    bands[0] = (level, FLAT);
    let mut kids = vec![chunk(0x30, &grid(&bands, &[]), false)];
    match low {
        Some(codes) => {
            let mut high = plain(PROFILE);
            high.lpc = [codes; 8];
            high.scale = [(level, FLAT); 4];
            kids.push(chunk(0x40, &high.bytes(d), true));
        }
        None => {
            let high = [[PROFILE].as_slice(), &[0x88; 32]].concat();
            kids.push(chunk(0x40, &high, false));
        }
    }
    if let Some(codes) = second {
        kids.push(chunk(0x50, &whole(&codes).bytes(d), true));
    }
    frame(Some(FIVE_ONE), &kids, true)
}

/// Run `run` of a set: its name and its stream. `rng` runs on from run to run of the set.
fn stream(seed: u64, run: u64, kind: Kind, rng: &mut Rng) -> (String, Vec<u8>) {
    const EDGES: [f64; 8] = [2e-7, 3e-7, 4e-7, 5e-7, 6e-7, 7e-7, 8e-7, 1.2e-6];
    const WIDE: [f64; 9] = [1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 1e-1, 1.0, 100.0];
    let frames = if kind == Kind::Long { 40 } else { 12 };
    let shape = match kind {
        Kind::Mixed => run % 8,
        Kind::Long => 8,
        Kind::Loud => 4 + run % 3,
    };
    let quiet = kind == Kind::Loud;
    let mut d = Digits((seed * 100_003 + run) as u32);
    let mut data = Vec::new();
    let part = |k: u64, c: [u32; 8]| match k % 2 {
        0 => (Some(c), None),
        _ => (None, Some(c)),
    };
    match shape {
        0..=3 => {
            let k = rng.below(7) as usize;
            let set = rng.pick(EDGES[k], EDGES[k + 1]);
            let first = (shape >= 2).then(|| rng.pick(1e-6, 1e-3));
            for i in 0..frames {
                let codes = if i < 3 { first.unwrap_or(set) } else { set };
                let (a, b) = part(shape, codes);
                data.extend(one(30, false, a, b, &mut d));
            }
        }
        4..=6 | 8 => {
            let level = if quiet {
                25 + rng.below(31)
            } else {
                5 + rng.below(51)
            } as u32;
            let both = if shape == 8 { run % 3 == 2 } else { shape == 6 };
            let mut i = 0;
            while i < frames {
                let k = rng.below(8) as usize;
                let set = rng.pick(WIDE[k], WIDE[k + 1]);
                let held = if shape == 8 {
                    4 + rng.below(17)
                } else {
                    1 + rng.below(4)
                } as usize;
                for _ in 0..held.min(frames - i) {
                    let which = if shape == 8 { run } else { shape };
                    let (a, b) = if both {
                        (Some(set), Some(set))
                    } else {
                        part(which, set)
                    };
                    data.extend(one(level, quiet, a, b, &mut d));
                }
                i += held;
            }
        }
        _ => {
            let level = 20 + rng.below(30) as u32;
            for _ in 0..frames {
                let (a, b) = (rng.pick(0.0, 8e-7), rng.pick(0.0, 8e-7));
                data.extend(one(level, false, Some(a), Some(b), &mut d));
            }
        }
    }
    (format!("s{seed}_r{run:04}_k{shape}"), data)
}

/// Every run of [`SETS`] in turn.
fn each_run(mut f: impl FnMut(&str, &[u8])) {
    for (seed, runs, kind) in SETS {
        let mut rng = Rng::new(seed);
        for run in 0..runs {
            let (name, data) = stream(seed, run, kind, &mut rng);
            f(&name, &data);
        }
    }
}

/// Writes the 6,700 runs into the folder `PIERIA_LBR_RUNS` names, as `NAME.dtshd`.
#[test]
#[ignore = "writes 6,700 streams for measure_runs"]
fn write_runs() {
    let folder = std::env::var_os("PIERIA_LBR_RUNS").expect("PIERIA_LBR_RUNS names a folder");
    let folder = std::path::Path::new(&folder);
    each_run(|name, data| std::fs::write(folder.join(format!("{name}.dtshd")), data).unwrap());
}

/// What a build's decodes show of the frames a factor takes.
#[derive(Default, Clone, Copy)]
struct Tally {
    taken: usize,
    past: usize,
    worst: f64,
}

/// Measures the bound over the runs against each build of ffmpeg whose decodes are in a
/// subfolder of the folder `PIERIA_LBR_RUNS` names, and fails if a frame taken as complete is a
/// step or more from one of them. To make the decodes, write the streams with `write_runs`,
/// then with each build, in a subfolder named after it:
///
/// ```sh
/// for f in ../*.dtshd; do
///     ffmpeg -v error -f dts -i "$f" -f f32le "$(basename "$f" .dtshd).f32"
/// done
/// ```
///
/// A run's first frame isn't counted. For each build it prints the frames within a step; for
/// each of [`FACTORS`], the frames taken (where the factor times the spread, [`ROUNDING`] of the
/// peak and [`QUIET`] sum to no more than [`AUDIBLE`]), those of them a step or more off and the
/// worst of them in steps; and the largest difference, less the transforms' share, over the
/// spread, among frames with a spread under 1e-4 that are 0.05 of a step or more off.
#[test]
#[ignore = "needs decodes by builds of ffmpeg, see its comment"]
fn measure_runs() {
    let folder = std::env::var_os("PIERIA_LBR_RUNS").expect("PIERIA_LBR_RUNS names a folder");
    let mut builds: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    builds.sort();
    assert!(!builds.is_empty(), "no build's subfolder");
    let mut tallies = vec![[Tally::default(); FACTORS.len()]; builds.len()];
    let mut within = vec![0usize; builds.len()];
    let mut ratios = vec![0.0f64; builds.len()];
    let mut frames = 0;
    each_run(|name, data| {
        let mut decoder = LbrDecoder::new();
        let (mut ours, mut states) = (Vec::new(), Vec::new());
        let mut at = 0;
        while at < data.len() {
            let (frame, len) = decoder.decode(&data[at..]).unwrap();
            let (left, right) = (
                frame.audio.channel(0).unwrap(),
                frame.audio.channel(1).unwrap(),
            );
            ours.extend(left.iter().zip(right).flat_map(|(l, r)| [*l, *r]));
            at += len;
            states.push((decoder.spread, decoder.matching));
        }
        frames += states.len() - 1;
        for (b, build) in builds.iter().enumerate() {
            let bytes = std::fs::read(build.join(format!("{name}.f32"))).unwrap();
            let theirs = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b));
            let theirs: Vec<f32> = theirs.collect();
            for (i, &(spread, matching)) in states.iter().enumerate().skip(1) {
                let span = i * 8192..(i + 1) * 8192;
                let (Some(p), Some(w)) = (ours.get(span.clone()), theirs.get(span)) else {
                    panic!("{name}: frame {i} is missing from a decode");
                };
                let apart = p.iter().zip(w).fold(0.0f64, |m, (p, w)| {
                    let d = (f64::from(*p) - f64::from(*w)).abs();
                    if d.is_nan() { f64::INFINITY } else { m.max(d) }
                });
                let peak = f64::from(p.iter().fold(0.0f32, |m, s| m.max(s.abs())));
                let rounding = ROUNDING * peak + QUIET;
                within[b] += usize::from(apart < AUDIBLE);
                for (tally, factor) in tallies[b].iter_mut().zip(FACTORS) {
                    let taken = factor * spread + rounding <= AUDIBLE;
                    assert!(factor != CARRY || taken == matching, "{name} frame {i}");
                    if taken {
                        tally.taken += 1;
                        tally.past += usize::from(apart >= AUDIBLE);
                        tally.worst = tally.worst.max(apart / AUDIBLE);
                    }
                }
                if spread > 0.0 && spread < 1e-4 && apart >= 0.05 * AUDIBLE {
                    ratios[b] = ratios[b].max((apart - rounding) / spread);
                }
            }
        }
    });
    for (b, build) in builds.iter().enumerate() {
        let name = build.file_name().unwrap().to_string_lossy();
        println!("{name}: {frames} frames, {} within a step", within[b]);
        for (tally, factor) in tallies[b].iter().zip(FACTORS) {
            let Tally { taken, past, worst } = tally;
            println!("  factor {factor}: {taken} taken, {past} past a step, worst {worst:.3}");
        }
        println!("  largest difference over the spread: {:.1}", ratios[b]);
    }
    for (tallies, build) in tallies.iter().zip(&builds) {
        for (tally, factor) in tallies.iter().zip(FACTORS) {
            assert!(factor != CARRY || tally.past == 0, "{}", build.display());
        }
    }
}
