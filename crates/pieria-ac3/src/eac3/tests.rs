//! Decoding E-AC-3 frames the tests' own writer makes, for what ffmpeg's encoder doesn't write.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Error;
use pieria_headers::ac3::location;

use crate::{Decoder, Options};
use writer::{Spec, SpxSpec, frame};

mod writer;

fn quiet() -> Options {
    Options {
        dither: false,
        ..Options::default()
    }
}

#[test]
fn decodes_every_number_of_blocks_and_rate() {
    for (blocks, fscod, reduced, rate) in [
        (1, 0, false, 48_000),
        (2, 1, false, 44_100),
        (3, 2, false, 32_000),
        (6, 0, true, 24_000),
        (6, 1, true, 22_050),
        (6, 2, true, 16_000),
    ] {
        let spec = Spec {
            blocks,
            fscod,
            reduced,
            acmod: 7,
            lfe: true,
            coupling: Some((2, 10, false)),
            metadata: true,
            short: true,
            seed: blocks as u32 * 7 + u32::from(fscod),
            ..Spec::default()
        };
        let data = frame(&spec);
        let mut d = Decoder::new(quiet());
        let (f, len) = d.decode(&data).unwrap();
        assert_eq!(len, data.len());
        assert_eq!((f.audio.sample_rate, f.audio.len), (rate, blocks * 256));
        assert_eq!((f.audio.channels, f.locations), (6, f.layout.mask()));
        // The writer and the decoder agree on where every block starts and ends.
        let starts = writer::written(&spec).1;
        assert_eq!(&d.block_bits()[..=blocks], starts.as_slice());
        assert!(
            d.block_bits()[blocks..]
                .iter()
                .all(|&b| b == starts[blocks])
        );
    }
}

#[test]
fn decodes_the_adaptive_hybrid_transform() {
    // Every set, or some: the coupling channel and LFE alone, or full-bandwidth channels.
    for aht in [
        [true; 7],
        [true, false, true, false, false, false, false],
        [false, false, false, false, false, true, true],
    ] {
        let spec = Spec {
            acmod: 7,
            lfe: true,
            coupling: Some((2, 10, false)),
            aht,
            seed: 5,
            ..Spec::default()
        };
        let (data, starts) = writer::written(&spec);
        let mut d = Decoder::new(quiet());
        let (f, len) = d.decode(&data).unwrap();
        assert_eq!((len, f.audio.channels), (data.len(), 6));
        assert!(f.audio.samples.iter().any(|&s| s != 0.0));
        assert_eq!(&d.block_bits()[..], starts.as_slice());
    }
}

/// Spectral extension from bin 73 to 181 in bands of 12 and 24, copied from bin 25, blended
/// with no noise (`spxblnd` 31 and a last band of 24).
const SPX: SpxSpec = SpxSpec {
    copy: 0,
    begf: 2,
    endf: 5,
    own_structure: true,
    blend: 31,
    attenuation: None,
};

#[test]
fn decodes_spectral_extension_and_enhanced_coupling() {
    let cpl = Some((0, 0, false));
    for spec in [
        Spec {
            acmod: 1,
            spx: Some(SpxSpec { blend: 0, ..SPX }),
            ..Spec::default()
        },
        Spec {
            spx: Some(SpxSpec {
                attenuation: Some(31),
                own_structure: false,
                ..SPX
            }),
            ..Spec::default()
        },
        Spec {
            acmod: 7,
            lfe: true,
            coupling: Some((1, 0, true)),
            spx: Some(SpxSpec { begf: 6, ..SPX }),
            ..Spec::default()
        },
        Spec {
            coupling: cpl,
            ecpl: Some((0, 15)),
            ..Spec::default()
        },
        Spec {
            acmod: 6,
            coupling: cpl,
            ecpl: Some((10, 0)),
            spx: Some(SpxSpec {
                begf: 7,
                endf: 7,
                ..SPX
            }),
            aht: [true, false, true, false, false, true, false],
            ..Spec::default()
        },
    ] {
        let (data, starts) = writer::written(&spec);
        let mut d = Decoder::new(quiet());
        let (f, len) = d.decode(&data).unwrap();
        assert_eq!(len, data.len());
        assert!(f.audio.samples.iter().any(|&s| s != 0.0));
        assert_eq!(&d.block_bits()[..], starts.as_slice());
    }
}

/// Each unit of `data` decoded: the channels, in the decoder's order.
fn channels(data: &[u8]) -> Vec<Vec<f32>> {
    let mut decoder = Decoder::new(quiet());
    let mut out: Vec<Vec<f32>> = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (f, len) = decoder.decode(&data[at..]).unwrap();
        out.resize(usize::from(f.audio.channels), Vec::new());
        for (c, samples) in out.iter_mut().enumerate() {
            samples.extend_from_slice(f.audio.channel(c).unwrap());
        }
        at += len;
    }
    out
}

/// The frames of a raw E-AC-3 stream.
fn frames(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let words = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]) & 0x7ff) + 1;
        out.push(&data[at..at + 2 * words]);
        at += 2 * words;
    }
    out
}

#[test]
fn a_dependent_substream_adds_to_ffmpegs_5_1() {
    // ffmpeg's 5.1 frames, each followed by a dependent substream replacing the surrounds and
    // adding the back channels: the front and LFE channels are ffmpeg's, the rest the
    // dependent substream's.
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files/5.1.eac3");
    let core = std::fs::read(path).unwrap();
    let back = Spec {
        stream_type: 1,
        acmod: 6,
        chanmap: Some(location::LS | location::RS | location::LRS_RRS),
        ..Spec::default()
    };
    let mut joined = Vec::new();
    let mut alone = Vec::new();
    for (i, f) in frames(&core).into_iter().enumerate() {
        let seed = i as u32 + 5;
        joined.extend_from_slice(f);
        joined.extend(frame(&Spec {
            seed,
            ..back.clone()
        }));
        // The same channels as an independent 2/2 substream of their own.
        alone.extend(frame(&Spec {
            stream_type: 0,
            chanmap: None,
            seed,
            ..back.clone()
        }));
    }
    let both = channels(&joined);
    let five = channels(&core);
    let four = channels(&alone);
    assert_eq!(both.len(), 8);
    // L C R, then Ls Rs Lrs Rrs from the dependent substream, then LFE.
    assert_eq!(both[..3], five[..3]);
    assert_eq!(both[7], five[5]);
    assert_eq!(both[3..7], four[..]);
}

#[test]
fn a_dependent_substream_without_a_map_replaces_its_channels() {
    let core = Spec {
        acmod: 7,
        lfe: true,
        ..Spec::default()
    };
    let centre = Spec {
        stream_type: 1,
        acmod: 1,
        lfe: true,
        seed: 9,
        ..Spec::default()
    };
    let both = channels(&[frame(&core), frame(&centre)].concat());
    let five = channels(&frame(&core));
    let own = channels(&frame(&Spec {
        stream_type: 0,
        ..centre
    }));
    assert_eq!(both.len(), 6);
    assert_eq!((&both[0], &both[2..5]), (&five[0], &five[2..5]));
    assert_eq!((&both[1], &both[5]), (&own[0], &own[1]));
}

#[test]
fn other_programmes_are_stepped_over() {
    let first = Spec::default();
    let second = Spec {
        substream_id: 1,
        acmod: 7,
        seed: 3,
        ..Spec::default()
    };
    let its_dependent = Spec {
        stream_type: 1,
        acmod: 1,
        seed: 4,
        ..Spec::default()
    };
    let unit = [frame(&first), frame(&second), frame(&its_dependent)].concat();
    let mut decoder = Decoder::new(quiet());
    let (f, len) = decoder.decode(&unit).unwrap();
    assert_eq!((len, f.audio.channels), (unit.len(), 2));
    assert_eq!(channels(&unit), channels(&frame(&first)));
    // A stream that starts in another programme is refused there.
    let at = frame(&first).len();
    assert!(matches!(
        Decoder::default().decode(&unit[at..]),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn a_channel_map_must_match_the_coded_channels() {
    let core = frame(&Spec::default());
    let wrong = frame(&Spec {
        stream_type: 1,
        acmod: 2,
        chanmap: Some(location::LRS_RRS | location::C),
        ..Spec::default()
    });
    assert!(matches!(
        Decoder::default().decode(&[core, wrong].concat()),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn a_reduced_rate_decodes_the_same_bits_to_the_same_samples() {
    // fscod2 picks the hearing threshold of the rate it halves, so the same frame read at
    // 48 kHz and at 24 kHz decodes to the same samples.
    for fscod in 0..3 {
        let spec = Spec {
            fscod,
            lfe: true,
            coupling: Some((0, 12, false)),
            ..Spec::default()
        };
        let full = frame(&spec);
        let half = frame(&Spec {
            reduced: true,
            ..spec
        });
        assert_eq!(channels(&full), channels(&half));
        let mut decoder = Decoder::default();
        assert_eq!(
            decoder.decode(&half).unwrap().0.audio.sample_rate,
            [24_000, 22_050, 16_000][usize::from(fscod)]
        );
    }
}

/// `frames` frames of `spec`, each from the next seed.
fn stream(spec: &Spec, frames: u32) -> Vec<u8> {
    (0..frames)
        .flat_map(|i| {
            frame(&Spec {
                seed: spec.seed + i,
                ..spec.clone()
            })
        })
        .collect()
}

/// `frames` units of an independent substream and the dependent substreams after it.
fn programme(independent: &Spec, dependents: &[Spec], frames: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..frames {
        for spec in std::iter::once(independent).chain(dependents) {
            out.extend(frame(&Spec {
                seed: spec.seed + 100 * i,
                ..spec.clone()
            }));
        }
    }
    out
}

/// The streams `tests/files/make.sh` asks for, by name: what the writer makes that ffmpeg's
/// encoder doesn't.
fn crafted(for_ffmpeg: bool) -> Vec<(&'static str, Vec<u8>)> {
    let core = Spec {
        acmod: 7,
        lfe: true,
        coupling: Some((3, 9, false)),
        for_ffmpeg,
        seed: 10,
        ..Spec::default()
    };
    let back = Spec {
        stream_type: 1,
        acmod: 6,
        chanmap: Some(location::LS | location::RS | location::LRS_RRS),
        seed: 20,
        ..Spec::default()
    };
    let blocks = |n, seed| Spec {
        blocks: n,
        metadata: true,
        short: true,
        coupling: Some((1, 7, true)),
        seed,
        ..core.clone()
    };
    vec![
        ("crafted-1-block.eac3", stream(&blocks(1, 30), 24)),
        ("crafted-2-blocks.eac3", stream(&blocks(2, 40), 12)),
        ("crafted-3-blocks.eac3", stream(&blocks(3, 50), 8)),
        (
            "crafted-7.1.eac3",
            programme(&core, std::slice::from_ref(&back), 5),
        ),
        (
            "crafted-7.1-dynrng.eac3",
            programme(
                &Spec {
                    dynrng: Some(0x40),
                    ..core.clone()
                },
                &[Spec {
                    dynrng: Some(0xe0),
                    ..back
                }],
                5,
            ),
        ),
    ]
    .into_iter()
    .chain(tool_streams(&core, for_ffmpeg))
    .collect()
}

/// The crafted streams of annex E's coding tools: spectral extension, enhanced coupling and the
/// adaptive hybrid transform.
fn tool_streams(core: &Spec, for_ffmpeg: bool) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (
            "crafted-spx.eac3",
            stream(
                &Spec {
                    spx: Some(SPX),
                    seed: 80,
                    ..Spec::default()
                },
                5,
            ),
        ),
        (
            "crafted-spx-5.1.eac3",
            stream(
                &Spec {
                    coupling: Some((0, 0, false)),
                    spx: Some(SpxSpec {
                        begf: 4,
                        endf: 7,
                        own_structure: false,
                        attenuation: Some(9),
                        ..SPX
                    }),
                    seed: 90,
                    ..core.clone()
                },
                5,
            ),
        ),
        (
            "crafted-ecpl.eac3",
            stream(
                &Spec {
                    coupling: Some((0, 0, false)),
                    ecpl: Some((2, 0)),
                    spx: Some(SpxSpec { begf: 4, ..SPX }),
                    seed: 100,
                    ..core.clone()
                },
                5,
            ),
        ),
        (
            "crafted-aht.eac3",
            stream(
                &Spec {
                    aht: [true, true, false, false, false, false, false],
                    // Every bin has bits: ffmpeg fills those without with noise.
                    snr: (20, 0),
                    quietest: 6,
                    for_ffmpeg,
                    seed: 60,
                    ..Spec::default()
                },
                5,
            ),
        ),
        (
            "crafted-aht-5.1.eac3",
            stream(
                &Spec {
                    aht: [true, false, true, false, true, true, true],
                    quietest: 8,
                    seed: 70,
                    ..core.clone()
                },
                5,
            ),
        ),
    ]
}

/// Writes the crafted streams into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// the copies ffmpeg decodes for the references into the one `PIERIA_WRITE_FOR_FFMPEG` names;
/// and checks that those committed are what the writer makes.
#[test]
fn crafted_files_are_current() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for (name, data) in crafted(false) {
        if let Some(out) = std::env::var_os("PIERIA_WRITE_CRAFTED") {
            std::fs::write(std::path::Path::new(&out).join(name), &data).unwrap();
        } else if let Ok(committed) = std::fs::read(folder.join(name)) {
            assert!(
                committed == data,
                "{name} differs from what the writer makes"
            );
        }
    }
    if let Some(out) = std::env::var_os("PIERIA_WRITE_FOR_FFMPEG") {
        for (name, data) in crafted(true) {
            std::fs::write(std::path::Path::new(&out).join(name), &data).unwrap();
        }
    }
}
