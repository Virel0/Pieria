//! The decoder on streams the tests write ([`crate::synth`]): each stream's pictures are
//! compared with checksums of what ffmpeg's decoder gave for the same stream when the test
//! was written (`tests/README.md` says how they are made again).

use pieria_core::{Limits, Threads};
use pieria_headers::vc1::{FrameCoding, PictureType, Profile};

use crate::synth::{self, Config};
use crate::{Stats, decode_threaded};

use PictureType::{B, Bi, I, P};

mod fields;
mod luma;

/// FNV-1a over a picture's planes, line by line.
fn checksum(hash: &mut u64, p: &crate::Picture<'_>) {
    for plane in 0..3 {
        for line in p.lines(plane) {
            for &b in line {
                *hash = (*hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3);
            }
        }
    }
}

/// Decodes `units` on `threads` threads: the pictures' checksum, their types in output order
/// and the decoder's counts. With `VC1_SYNTH_DUMP` naming a folder, the pictures are also
/// written there as planar samples.
fn decode(name: &str, units: &[Vec<u8>], threads: usize) -> (u64, Vec<PictureType>, Stats) {
    let mut hash = 0xCBF2_9CE4_8422_2325;
    let mut kinds = Vec::new();
    let mut raw = Vec::new();
    let dump = std::env::var_os("VC1_SYNTH_DUMP");
    let stats = decode_threaded(Threads::new(threads), Limits::default(), |d| {
        let mut sink = |p: &crate::Picture<'_>| {
            checksum(&mut hash, p);
            kinds.push(p.kind);
            if dump.is_some() {
                (0..3).for_each(|plane| p.lines(plane).for_each(|l| raw.extend_from_slice(l)));
            }
        };
        // A stream the decoder refuses part way gives the pictures before.
        if units.iter().all(|unit| d.push(unit, &mut sink).is_ok()) {
            let _ = d.finish(&mut sink);
        }
        d.stats()
    })
    .unwrap();
    if let Some(dir) = dump {
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.yuv")), raw).unwrap();
    }
    (hash, kinds, stats)
}

/// Writes the stream of `config` and `pictures`, decodes it on one thread and on three, and
/// checks that nothing was concealed, that both give the same, and gives the checksum.
fn run(name: &str, config: &Config, pictures: &[PictureType]) -> u64 {
    let units = synth::stream(config, pictures);
    if let Some(dir) = std::env::var_os("VC1_SYNTH_DUMP") {
        let ext = if config.advanced() { "vc1" } else { "rcv" };
        let path = std::path::Path::new(&dir).join(format!("{name}.{ext}"));
        std::fs::write(path, synth::file(config, &units)).unwrap();
    }
    let (hash, kinds, stats) = decode(name, &units, 1);
    assert_eq!(
        stats.damaged_slices, 0,
        "{name}: damage in a stream written whole"
    );
    assert_eq!(stats.concealed, 0, "{name}");
    assert_eq!(
        kinds.len(),
        pictures.len(),
        "{name}: every picture comes out"
    );
    let threaded = decode(name, &units, 3);
    assert_eq!(
        (hash, kinds, stats),
        threaded,
        "{name}: threads change nothing"
    );
    if std::env::var_os("VC1_SYNTH_PRINT").is_some() {
        println!("(\"{name}\", {hash:#018X}),");
    }
    hash
}

/// The streams: a name, what it is made with, and its pictures in coded order. Each profile
/// and way of coding frames has a plain stream, one for each coding tool, and one with all.
fn streams() -> Vec<(String, Config, Vec<PictureType>)> {
    let simple = Config {
        fast_uv_mc: true,
        ..Config::new(Profile::Simple, (64, 48), 1)
    };
    let main = Config {
        max_b_frames: 2,
        ..Config::new(Profile::Main, (80, 64), 2)
    };
    let advanced = Config::new(Profile::Advanced, (96, 64), 3);
    let interlaced = Config {
        interlace: true,
        fcm: FrameCoding::FrameInterlace,
        ..Config::new(Profile::Advanced, (96, 64), 4)
    };
    let ip = vec![I, P, P, P, I, P, P];
    let ipb = vec![I, P, B, B, P, B, P, Bi, I, P, B];
    type Tool = (&'static str, fn(&mut Config));
    let tools: [Tool; 12] = [
        ("plain", |_| {}),
        ("loop-filter", |c| c.loop_filter = true),
        ("transforms", |c| c.vstransform = true),
        ("long-vectors", |c| c.extended_mv = true),
        ("dquant-1", |c| c.dquant = 1),
        ("dquant-2", |c| c.dquant = 2),
        ("overlap", |c| c.overlap = true),
        ("overlap-coarse", |c| (c.overlap, c.pqindex) = (true, 20)),
        ("quantizer-1", |c| c.quantizer = 1),
        ("quantizer-2", |c| c.quantizer = 2),
        ("slow-chroma", |c| c.fast_uv_mc = !c.fast_uv_mc),
        ("all", |c| {
            (c.loop_filter, c.vstransform, c.extended_mv) = (true, true, true);
            (c.dquant, c.overlap, c.quantizer) = (1, true, 3);
        }),
    ];
    let mut all = Vec::new();
    let bases = [
        ("simple", simple, &ip),
        ("main", main, &ipb),
        ("advanced", advanced, &ipb),
        ("interlaced", interlaced, &ipb),
    ];
    for (base, config, pictures) in bases {
        for (n, (tool, set)) in tools.iter().enumerate() {
            let simple = config.profile == Profile::Simple;
            // The Simple profile has no loop filter, long vectors or varying quantizer, and
            // its chroma vectors are always rounded (annex D).
            if simple && [1, 3, 4, 5, 10, 11].contains(&n) {
                continue;
            }
            let mut c = config.clone();
            c.seed = c.seed * 100 + n as u64;
            set(&mut c);
            all.push((format!("{base}-{tool}"), c, pictures.clone()));
        }
    }
    let extra: [(&str, Config); 4] = [
        (
            "main-range-reduction",
            Config {
                range_reduction: true,
                ..all[12].1.clone()
            },
        ),
        (
            "advanced-odd-size",
            Config {
                loop_filter: true,
                overlap: true,
                ..Config::new(Profile::Advanced, (90, 58), 9)
            },
        ),
        (
            "advanced-slices",
            Config {
                slices: true,
                loop_filter: true,
                overlap: true,
                ..Config::new(Profile::Advanced, (96, 64), 10)
            },
        ),
        (
            "interlaced-slices",
            Config {
                slices: true,
                loop_filter: true,
                interlace: true,
                fcm: FrameCoding::FrameInterlace,
                ..Config::new(Profile::Advanced, (96, 64), 11)
            },
        ),
    ];
    for (name, config) in extra {
        all.push((name.to_string(), config, ipb.clone()));
    }
    all
}

/// What each stream's pictures hash to. ffmpeg's decoder gave the same pictures for every
/// stream but those in [`STANDARD_ONLY`].
const EXPECTED: &[(&str, u64)] = &[
    ("simple-plain", 0x1774BE72076E55AF),
    ("simple-transforms", 0xA959091B6C6E1FF0),
    ("simple-overlap", 0x764C5EA9E57EB52C),
    ("simple-overlap-coarse", 0x69C017C0E2B085EF),
    ("simple-quantizer-1", 0xABD7B54BA804CD89),
    ("simple-quantizer-2", 0xFD79ABE05B3C165B),
    ("main-plain", 0xCF7CB3AC23509FC3),
    ("main-loop-filter", 0x08276AD3C3AC1307),
    ("main-transforms", 0xFD77B02249D8C40C),
    ("main-long-vectors", 0x27B34B5C733B4C82),
    ("main-dquant-1", 0x3C628E934F2B9097),
    ("main-dquant-2", 0xDDADE1FB9EF60964),
    ("main-overlap", 0xC168BA38BAD6ADC8),
    ("main-overlap-coarse", 0x3E954C46DACB12F1),
    ("main-quantizer-1", 0x3378EF10D5C43D61),
    ("main-quantizer-2", 0xE5B518A96E845F81),
    ("main-slow-chroma", 0x4543A6CF529CFFAF),
    ("main-all", 0x9E50EFA986CF1C52),
    ("advanced-plain", 0x7ECB78B63A11D776),
    ("advanced-loop-filter", 0x2E2AC449DECBC6A2),
    ("advanced-transforms", 0xA594527D35F71312),
    ("advanced-long-vectors", 0x746C53B852FD9AE6),
    ("advanced-dquant-1", 0x0AEC6B2F67C5713D),
    ("advanced-dquant-2", 0x1DCF58F36BB58891),
    ("advanced-overlap", 0x8AF3AC4CA8E47B68),
    ("advanced-overlap-coarse", 0xD35ADDF35F09506E),
    ("advanced-quantizer-1", 0x9A28AA3A8CEAD403),
    ("advanced-quantizer-2", 0x9933BB484B232045),
    ("advanced-slow-chroma", 0x5BA9586B3FFE9191),
    ("advanced-all", 0xC66E2E38408B9F86),
    ("interlaced-plain", 0xB11F67C65A736BB3),
    ("interlaced-loop-filter", 0x124B8A4D2C85ADF3),
    ("interlaced-transforms", 0xD0AA158E39AFD33C),
    ("interlaced-long-vectors", 0x461BE57EE5729BBC),
    ("interlaced-dquant-1", 0xD4FF88CB40F5AA52),
    ("interlaced-dquant-2", 0xDAD2FA1726CFBE76),
    ("interlaced-overlap", 0xFC0FBCDAC8384E18),
    ("interlaced-overlap-coarse", 0xB43AF6C4D3A41152),
    ("interlaced-quantizer-1", 0xF69645D19C98722B),
    ("interlaced-quantizer-2", 0x0D5CE910E9BB6E83),
    ("interlaced-slow-chroma", 0x9356B6D6C326340F),
    ("interlaced-all", 0x60E55A9A16DBDD47),
    ("main-range-reduction", 0x3B469A4108C7C1A2),
    ("advanced-odd-size", 0xE22D619B8B156596),
    ("advanced-slices", 0x196002D7905D9F82),
    ("interlaced-slices", 0x4AD83B88E449209A),
];

/// The streams ffmpeg's decoder gave other pictures for: there the decoder follows the
/// standard (`docs/observations/vc1-cpu-decode.md`).
const STANDARD_ONLY: &[&str] = &[
    "main-dquant-2",
    "advanced-dquant-2",
    "interlaced-dquant-2",
    "main-slow-chroma",
    "advanced-slow-chroma",
    "interlaced-slow-chroma",
    "main-range-reduction",
];

#[test]
fn written_streams_decode_as_recorded() {
    for (name, config, pictures) in streams() {
        let name = name.as_str();
        let hash = run(name, &config, &pictures);
        if std::env::var_os("VC1_SYNTH_PRINT").is_some() {
            continue;
        }
        let expected = EXPECTED.iter().find(|e| e.0 == name).map(|e| e.1);
        assert_eq!(Some(hash), expected, "{name}");
    }
}

#[test]
fn streams_ffmpeg_disagrees_on_are_among_the_written() {
    let names: Vec<String> = streams().into_iter().map(|s| s.0).collect();
    assert!(STANDARD_ONLY.iter().all(|n| names.iter().any(|m| m == n)));
    assert_eq!(names.len(), EXPECTED.len());
}

/// A stream of every kind of picture, for the tests of damage.
fn mixed() -> Vec<Vec<u8>> {
    let config = Config {
        loop_filter: true,
        vstransform: true,
        overlap: true,
        ..Config::new(Profile::Advanced, (96, 64), 77)
    };
    synth::stream(&config, &[I, P, B, B, P, Bi, P, B])
}

#[test]
fn a_cut_picture_is_concealed_and_decoding_goes_on() {
    let mut units = mixed();
    // The first P picture loses its second half.
    let cut = units[3].len() / 2;
    units[3].truncate(cut);
    let (_, kinds, stats) = decode("cut", &units, 1);
    assert_eq!(kinds.len(), 8, "every picture still comes out");
    assert_eq!(stats.damaged_slices, 1);
    assert!(stats.concealed > 0 && stats.concealed < 24);
    assert_eq!(decode("cut", &units, 3).2, stats);
}

#[test]
fn pictures_without_their_anchors_are_passed_over() {
    let units = mixed();
    // Without the I picture nothing can be predicted until the next one: there is none.
    let headless: Vec<Vec<u8>> = units
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 2)
        .map(|(_, u)| u.clone())
        .collect();
    let (_, kinds, stats) = decode("headless", &headless, 1);
    assert!(kinds.is_empty());
    assert_eq!(stats.skipped, 7);
}

#[test]
fn noise_is_survived() {
    let mut rng = synth::Rng::new(5);
    for round in 0..200 {
        let mut units = mixed();
        // Bytes changed at random, in the headers as in the pictures.
        for _ in 0..1 + round % 7 {
            let u = rng.below(units.len() as u32) as usize;
            if units[u].len() > 1 {
                let at = 1 + rng.below(units[u].len() as u32 - 1) as usize;
                units[u][at] ^= 1 << rng.below(8);
            }
        }
        let (_, kinds, _) = decode("noise", &units, 1 + round % 3);
        assert!(kinds.len() <= 8);
    }
    // Units of noise alone, and a Simple profile stream's frames of it.
    let mut d = crate::Decoder::new(Limits::default());
    let mut count = 0;
    let layer = synth::stream(&Config::new(Profile::Main, (64, 48), 1), &[]);
    d.push(&layer[0], &mut |_| count += 1).unwrap();
    for len in 0..300 {
        let noise: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        d.push(&noise, &mut |_| count += 1).unwrap();
    }
    d.finish(&mut |_| count += 1).unwrap();
}

#[test]
fn limits_bound_the_frames() {
    let units = mixed();
    let limits = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    let mut d = crate::Decoder::new(limits);
    let failed = units.iter().any(|u| d.push(u, &mut |_| {}).is_err());
    assert!(failed, "a frame larger than the limit is refused");
}

#[test]
fn a_refused_unit_loses_no_picture_before_it_on_any_threads() {
    let limits = Limits {
        max_allocation: 1 << 16,
        ..Limits::default()
    };
    let mut units = mixed();
    // A frame past the limits, after a B picture a worker may still be decoding.
    units.push([&[0x0D][..], &[0xFF; 1 << 17]].concat());
    let pictures = |threads| {
        decode_threaded(Threads::new(threads), limits, |d| {
            let mut kinds = Vec::new();
            let mut sink = |p: &crate::Picture<'_>| kinds.push(p.kind);
            let refused = units.iter().any(|u| d.push(u, &mut sink).is_err());
            assert!(refused, "the last unit is refused");
            (kinds, d.stats())
        })
        .unwrap()
    };
    let one = pictures(1);
    assert_eq!(one.0, [I, B, B, P, Bi, P, B]);
    assert_eq!(pictures(3), one);
}

#[test]
fn seed_files_are_the_written_streams() {
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let mut all = streams();
    all.extend(fields::streams());
    let mut seen = 0;
    for entry in std::fs::read_dir(files).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap();
        let (_, config, pictures) = all.iter().find(|s| s.0 == name).unwrap();
        let written = synth::file(config, &synth::stream(config, pictures));
        assert_eq!(std::fs::read(&path).unwrap(), written, "{name}");
        seen += 1;
    }
    assert_eq!(seen, 9);
}

/// Writes larger streams for timing the decoder, into the folder `VC1_BENCH_DIR` names:
/// 1280 × 720, 148 pictures with two B pictures between anchors but in the Simple profile, of each
/// profile and way of coding a frame, with the loop filter where there is one and every transform.
#[test]
#[ignore = "writes files for benchmarks"]
fn writes_benchmark_streams() {
    let Some(dir) = std::env::var_os("VC1_BENCH_DIR") else {
        return;
    };
    let mut pictures = vec![I];
    for group in 0..49 {
        pictures.extend(if group % 12 == 11 {
            [I, B, B]
        } else {
            [P, B, B]
        });
    }
    let of = |profile| Config {
        loop_filter: profile != Profile::Simple,
        fast_uv_mc: profile == Profile::Simple,
        vstransform: true,
        pqindex: 6,
        ..Config::new(profile, (1280, 720), 2026)
    };
    let interlaced = |fcm| Config {
        interlace: true,
        fcm,
        ..of(Profile::Advanced)
    };
    let main = Config {
        max_b_frames: 2,
        ..of(Profile::Main)
    };
    for (name, config) in [
        ("progressive-720.vc1", of(Profile::Advanced)),
        (
            "interlaced-720.vc1",
            interlaced(FrameCoding::FrameInterlace),
        ),
        ("fields-720.vc1", interlaced(FrameCoding::FieldInterlace)),
        ("main-720.rcv", main),
        ("simple-720.rcv", of(Profile::Simple)),
    ] {
        let mut pictures = pictures.clone();
        if config.profile == Profile::Simple {
            // The Simple profile has no B pictures.
            pictures
                .iter_mut()
                .filter(|k| **k == B)
                .for_each(|k| *k = P);
        }
        let units = synth::stream(&config, &pictures);
        let path = std::path::Path::new(&dir).join(format!("vc1-{name}"));
        std::fs::write(path, synth::file(&config, &units)).unwrap();
    }
}

#[test]
fn threads_agree_on_streams_whose_settings_were_changed() {
    // A Main profile stream with every tool, its `STRUCT_C` bits flipped one at a time
    // (`SYNCMARKER` among them): the pictures no longer read as written, and what is left of
    // them must not depend on which frame a picture was decoded into.
    let (_, config, pictures) = streams().into_iter().find(|s| s.0 == "main-all").unwrap();
    let units = synth::stream(&config, &pictures);
    for bit in 12..31 {
        let mut changed = units.clone();
        changed[0][8 + bit / 8] ^= 0x80 >> (bit % 8);
        let one = decode("changed", &changed, 1);
        assert_eq!(one, decode("changed", &changed, 3), "bit {bit}");
        assert_eq!(one, decode("changed", &changed, 2), "bit {bit}");
    }
}
