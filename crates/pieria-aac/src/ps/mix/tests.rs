use super::*;
use crate::Decoder;
use crate::ps::Reader;
use crate::sbr::qmf::Synthesis;
use crate::sbr::subbands;
use pieria_headers::aac::parse_adts;

/// Every frame's subbands before synthesis, from Pieria's SBR decode of a stream.
fn mono_subbands(data: &[u8]) -> Vec<Slots> {
    let header = parse_adts(data).unwrap();
    let mut decoder = Decoder::new_sbr(header.sample_rate, header.channel_configuration).unwrap();
    let (mut at, mut out) = (0, Vec::new());
    while at < data.len() {
        at += decoder.decode_adts(&data[at..]).unwrap().1;
        out.push(subbands(decoder.sbr_element().unwrap()));
    }
    out
}

/// One frame's parametric stereo data from a plan's line: the bits its extension gives it
/// and their bytes.
fn data(line: &str) -> (usize, Vec<u8>) {
    let (len, hex) = line.split_once(' ').unwrap();
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    (len.parse().unwrap(), bytes)
}

/// Both channels, made from the mono SBR decode and a plan's data: frames the reader refuses
/// pass the mono signal. Every frame but the last.
fn channels(plan: &str) -> (Vec<f32>, Vec<f32>) {
    let z = mono_subbands(include_bytes!("../../../tests/files/ps-mix-mono.aac"));
    let mut reader = Reader::new();
    let mut stereo = Stereo::new();
    let (mut left_bank, mut right_bank) = (Synthesis::new(), Synthesis::new());
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for (f, line) in plan.lines().enumerate().take(z.len() - 1) {
        let mut lookahead = [[ZERO; MAX_SPLIT]; REACH];
        for (slot, next) in lookahead.iter_mut().zip(&z[f + 1]) {
            slot.copy_from_slice(&next[..MAX_SPLIT]);
        }
        let (mut l, mut r) = ([[ZERO; SUBBANDS]; SLOTS], [[ZERO; SUBBANDS]; SLOTS]);
        let (len, bytes) = data(line);
        match reader.read(&bytes, 0, len) {
            Ok(frame) => stereo.frame(&frame, &z[f], &lookahead, &mut l, &mut r),
            Err(_) => stereo.bypass(&z[f], &mut l, &mut r),
        }
        for (bank, slots, out) in [
            (&mut left_bank, &l, &mut left),
            (&mut right_bank, &r, &mut right),
        ] {
            let mut pcm = vec![0.0f32; SUBBANDS * SLOTS];
            bank.frame(slots, &mut pcm);
            out.extend_from_slice(&pcm);
        }
    }
    (left, right)
}

/// Every sample within this share of ffmpeg's peak.
const BOUND: f32 = 1e-6;

/// Both channels from frame 0 against ffmpeg's, every fourth sample as the file holds them.
fn against_ffmpeg(plan: &str, ffmpeg: &[u8]) {
    let (left, right) = channels(plan);
    let want: Vec<f32> = ffmpeg
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let ours: Vec<f32> = left
        .iter()
        .zip(&right)
        .step_by(4)
        .flat_map(|(l, r)| [*l, *r])
        .collect();
    assert_eq!(ours.len(), want.len());
    let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let per_frame: Vec<f32> = ours
        .chunks(1024)
        .zip(want.chunks(1024))
        .map(|(a, b)| {
            a.iter()
                .zip(b)
                .fold(0.0f32, |d, (x, y)| d.max((x - y).abs()))
                / peak
        })
        .collect();
    let shown: Vec<String> = per_frame.iter().map(|v| format!("{v:.1e}")).collect();
    println!(
        "largest difference per frame, of the peak: {}",
        shown.join(" ")
    );
    let largest = per_frame.iter().fold(0.0f32, |d, v| d.max(*v));
    assert!(peak > 0.05, "{peak}");
    assert!(largest < BOUND, "{largest:e}");
}

/// 20 and 10 bands, coarse and fine steps, both ICC families, coded borders with an envelope
/// appended and one of no slots, a frame of no envelopes, IPD and OPD read, turned off and
/// kept, a refused frame and one after it before the next header.
#[test]
fn plan_a_matches_ffmpeg() {
    against_ffmpeg(
        include_str!("../../../tests/files/ps-mix-a.txt"),
        include_bytes!("../../../tests/files/ps-mix-a-ffmpeg.f32"),
    );
}

/// 34 bands, changes between the 20- and 34-band grids each way, IID off after 34 IID bands
/// (17 phase bands on the 20-band grid), 10 IID bands with 20 ICC bands, and IPD and OPD off.
#[test]
fn plan_b_matches_ffmpeg() {
    against_ffmpeg(
        include_str!("../../../tests/files/ps-mix-b.txt"),
        include_bytes!("../../../tests/files/ps-mix-b-ffmpeg.f32"),
    );
}

/// Headers without the extension while IPD and OPD are on, after 20 and 10 IID bands, moving
/// to 34 and 20 IID bands; then ICC off in coarse and fine steps.
#[test]
fn plan_c_matches_ffmpeg() {
    against_ffmpeg(
        include_str!("../../../tests/files/ps-mix-c.txt"),
        include_bytes!("../../../tests/files/ps-mix-c-ffmpeg.f32"),
    );
}

/// The working buffers are made once, at the first frame mixed, and kept: frames mixed,
/// mixed again without data, and refused make none. (A grid change makes a new decorrelator;
/// plan a has none.)
#[test]
fn frames_reuse_the_working_buffers() {
    let z = mono_subbands(include_bytes!("../../../tests/files/ps-mix-mono.aac"));
    let mut reader = Reader::new();
    let mut stereo = Stereo::new();
    let lookahead = [[ZERO; MAX_SPLIT]; REACH];
    let (mut l, mut r) = ([[ZERO; SUBBANDS]; SLOTS], [[ZERO; SUBBANDS]; SLOTS]);
    let before = MADE.with(std::cell::Cell::get);
    let mut mixed = 0;
    for (f, line) in include_str!("../../../tests/files/ps-mix-a.txt")
        .lines()
        .enumerate()
        .take(z.len())
    {
        let (len, bytes) = data(line);
        match reader.read(&bytes, 0, len) {
            Ok(frame) => {
                stereo.frame(&frame, &z[f], &lookahead, &mut l, &mut r);
                mixed += 1;
            }
            Err(_) => stereo.refused(reader.refusal()),
        }
        if stereo.repeat(&z[f], &lookahead, &mut l, &mut r) {
            mixed += 1;
        }
    }
    assert!(mixed > 12, "{mixed}");
    assert_eq!(MADE.with(std::cell::Cell::get) - before, 1);
}

/// The same bits, or both not a number (`docs/decisions/simd.md`).
fn same(a: &Slots, b: &Slots) -> bool {
    let bits = |x: f32| if x.is_nan() { u32::MAX } else { x.to_bits() };
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(x, y)| bits(x.re) == bits(y.re) && bits(x.im) == bits(y.im))
}

/// Mixing in lanes, as SBR's AVX2 copy does, gives the bits mixing band by band gives, slot by
/// slot in both channels: over the three plans' data on the test stream's subbands, and on
/// noise with zeros, subnormals, huge values, infinities and NaNs among it.
#[test]
fn lanes_mix_what_bands_mixed() {
    let z = mono_subbands(include_bytes!("../../../tests/files/ps-mix-mono.aac"));
    let mut state = 0x2545_f491u32;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    const ODD: [f32; 8] = [
        0.0,
        -0.0,
        1e-40,
        -1e-38,
        3e38,
        f32::INFINITY,
        f32::NAN,
        -1e-3,
    ];
    let plans = [
        include_str!("../../../tests/files/ps-mix-a.txt"),
        include_str!("../../../tests/files/ps-mix-b.txt"),
        include_str!("../../../tests/files/ps-mix-c.txt"),
    ];
    for noisy in [false, true] {
        for plan in plans {
            let mut reader = Reader::new();
            let (mut lanes, mut bands) = (Stereo::new(), Stereo::new());
            for (f, line) in plan.lines().enumerate().take(z.len() - 1) {
                let mut mono = z[f];
                if noisy {
                    for c in mono.iter_mut().flatten() {
                        let r = next();
                        c.re = match r % 16 {
                            0..8 => ODD[(r % 8) as usize],
                            _ => (r as i32) as f32 / 2e9,
                        };
                        c.im = (next() as i32) as f32 / 2e9;
                    }
                }
                let mut lookahead = [[ZERO; MAX_SPLIT]; REACH];
                for (slot, next) in lookahead.iter_mut().zip(&z[f + 1]) {
                    slot.copy_from_slice(&next[..MAX_SPLIT]);
                }
                let mut out = [[[ZERO; SUBBANDS]; SLOTS]; 4];
                let [l1, r1, l2, r2] = &mut out;
                let (len, bytes) = data(line);
                match reader.read(&bytes, 0, len) {
                    Ok(frame) => {
                        lanes.frame_on::<true>(&frame, &mono, &lookahead, l1, r1);
                        bands.frame_on::<false>(&frame, &mono, &lookahead, l2, r2);
                    }
                    Err(_) => {
                        lanes.refused(reader.refusal());
                        bands.refused(reader.refusal());
                    }
                }
                assert!(same(l1, l2) && same(r1, r2), "frame {f}");
                let again = lanes.repeat_on::<true>(&mono, &lookahead, l1, r1);
                assert_eq!(again, bands.repeat_on::<false>(&mono, &lookahead, l2, r2));
                assert!(same(l1, l2) && same(r1, r2), "frame {f} again");
            }
        }
    }
}
