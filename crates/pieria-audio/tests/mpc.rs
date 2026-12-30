//! Musepack files decode as `pieria-mpc` decodes them, with their speakers, from any time.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::Limits;
use pieria_probe::Codec;
use pieria_probe::speakers::{C, L, R};

fn open(name: &str) -> std::fs::File {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-mpc/tests/files");
    std::fs::File::open(path.join(name)).unwrap()
}

fn floats<'a>(audio: &Audio<'a>) -> &'a [f32] {
    match audio {
        Audio::Float(b) => &b.samples[..b.len],
        // Musepack decodes to floats, so nothing here equals its samples.
        Audio::Int(_) => &[],
    }
}

/// The first channel's samples, by its own decoder.
fn expected(source: &std::fs::File) -> Vec<f32> {
    let limits = Limits::default();
    let file = pieria_mpc::read(source, &limits).unwrap();
    let mut samples = Vec::new();
    pieria_mpc::each_block(source, &file, &limits, 0, |b| {
        samples.extend(&b.samples[..b.len]);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    samples
}

#[test]
fn decodes_as_its_decoder_does_and_says_the_speakers() {
    for (name, order) in [
        ("standard.mpc", &[L, R][..]),
        ("mono.mpc", &[C]),
        ("sv7.mpc", &[L, R]),
    ] {
        let source = open(name);
        let mut got: Vec<f32> = Vec::new();
        let decoded =
            pieria_audio::each_block(&source, None, &Limits::default(), |audio, speakers| {
                assert_eq!(speakers, order);
                got.extend(floats(audio));
                Ok(ControlFlow::Continue(()))
            })
            .unwrap();
        assert_eq!(decoded.codec, Codec::Musepack);
        assert_eq!(decoded.samples, got.len() as u64);
        assert_eq!(got, expected(&source), "{name}");
    }
}

#[test]
fn starts_at_the_sample_of_a_time() {
    for name in ["packets.mpc", "cut.mpc", "sv7.mpc"] {
        let source = open(name);
        let whole = expected(&source);
        for from_ns in [0, 1, 30_000_000, 100_000_000] {
            let mut next = None;
            pieria_audio::each_block_from(
                &source,
                None,
                &Limits::default(),
                from_ns,
                |_| {},
                |audio, _, at| {
                    let at = usize::try_from(at).unwrap();
                    if next.is_none() {
                        assert_eq!(at as u64, from_ns * 44_100 / 1_000_000_000);
                    }
                    let got = floats(audio);
                    assert_eq!(whole[at..at + got.len()], *got, "{name} from {from_ns}");
                    next = Some(at + got.len());
                    Ok(ControlFlow::Continue(()))
                },
            )
            .unwrap();
            assert_eq!(next, Some(whole.len()), "{name}");
        }
    }
}
