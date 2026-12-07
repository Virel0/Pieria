//! Every container and codec `pieria-audio` decodes, against what ffmpeg decoded from the same
//! files (`tests/files/make.sh` made both): the same samples per channel, which is what its
//! filters measure.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, Decoded, each_block};
use pieria_core::{Error, Limits};
use pieria_probe::Codec;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// Each file's name and the samples per channel ffmpeg decoded from it.
fn reference() -> Vec<(String, u64)> {
    let text = std::fs::read_to_string(path("reference.txt")).unwrap();
    text.lines()
        .map(|line| {
            let mut fields = line.split(' ');
            let name = fields.next().unwrap().to_owned();
            (name, fields.next().unwrap().parse().unwrap())
        })
        .collect()
}

/// Decodes `name`'s stream `stream`, checking every block as it comes, and says what it
/// decoded and how many samples per channel came in blocks.
fn decode(name: &str, stream: Option<usize>) -> Result<(Decoded, u64), Error> {
    let file = std::fs::File::open(path(name)).unwrap();
    let mut counted = 0;
    let decoded = each_block(&file, stream, &Limits::default(), |audio, speakers| {
        let (channels, len) = match audio {
            Audio::Int(b) => (b.channels, b.len),
            Audio::Float(b) => (b.channels, b.len),
        };
        assert_eq!(speakers.len(), usize::from(channels), "{name}");
        assert!(len > 0, "{name}: an empty block");
        counted += len as u64;
        Ok(ControlFlow::Continue(()))
    })?;
    Ok((decoded, counted))
}

#[test]
fn decodes_as_many_samples_as_ffmpeg_from_every_container_and_codec() {
    let files = reference();
    assert_eq!(files.len(), 55);
    for (name, expected) in files {
        let (decoded, counted) = decode(&name, None).unwrap();
        assert_eq!((decoded.samples, counted), (expected, expected), "{name}");
        let codec = match name.split(['.', '-']).next().unwrap() {
            "flac" => Codec::Flac,
            "pcm" => Codec::Pcm,
            "ac3" => Codec::Ac3,
            "eac3" => Codec::Eac3,
            "vorbis" => Codec::Vorbis,
            "mp3" => Codec::Mp3,
            "mp2" => Codec::Mp2,
            "aac" => Codec::Aac,
            "alac" => Codec::Alac,
            "wavpack" => Codec::WavPack,
            "opus" => Codec::Opus,
            _ => Codec::Dts,
        };
        // A raw E-AC-3 stream is told from AC-3 only by its frames; MP4 names MP3 only as
        // MPEG-1 audio, of any layer.
        match name.as_str() {
            "eac3.eac3" => {}
            "mp3.mp4" | "mp2.mp4" => {
                assert_eq!(decoded.codec, Codec::Other("mp4a.6B".into()));
            }
            _ => assert_eq!(decoded.codec, codec, "{name}"),
        }
    }
}

#[test]
fn knows_the_speakers_of_a_surround_stream() {
    use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};
    let file = std::fs::File::open(path("ac3.ac3")).unwrap();
    let mut seen = Vec::new();
    each_block(&file, None, &Limits::default(), |_, speakers| {
        seen = speakers.to_vec();
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(seen, [L, C, R, LS, RS, LFE1]);
    // AAC's 5.1, in the order its frames code the channels.
    let file = std::fs::File::open(path("aac.aac")).unwrap();
    each_block(&file, None, &Limits::default(), |_, speakers| {
        seen = speakers.to_vec();
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(seen, [C, L, R, LS, RS, LFE1]);
    // WavPack's 5.1, as its channel mask names them.
    let file = std::fs::File::open(path("wavpack.wv")).unwrap();
    each_block(&file, None, &Limits::default(), |_, speakers| {
        seen = speakers.to_vec();
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(seen, [L, R, C, LFE1, LS, RS]);
    // ALAC's 5.1, in the order Apple's cookie description gives.
    let file = std::fs::File::open(path("alac.m4a")).unwrap();
    each_block(&file, None, &Limits::default(), |_, speakers| {
        seen = speakers.to_vec();
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(seen, [C, L, R, LS, RS, LFE1]);
    // Opus's 5.1, mapping family 1, in Vorbis's order in Ogg and a transport stream; mapping
    // family 255 names none.
    for name in ["opus-5.1.opus", "opus-5.1.ts"] {
        let file = std::fs::File::open(path(name)).unwrap();
        each_block(&file, None, &Limits::default(), |_, speakers| {
            seen = speakers.to_vec();
            Ok(ControlFlow::Break(()))
        })
        .unwrap();
        assert_eq!(seen, [L, C, R, LS, RS, LFE1], "{name}");
    }
    let file = std::fs::File::open(path("opus-255.mka")).unwrap();
    each_block(&file, None, &Limits::default(), |_, speakers| {
        seen = speakers.to_vec();
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(seen, [0, 0]);
}

#[test]
fn stops_when_asked() {
    let file = std::fs::File::open(path("flac.mka")).unwrap();
    let mut blocks = 0;
    let decoded = each_block(&file, Some(0), &Limits::default(), |_, _| {
        blocks += 1;
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(blocks, 1);
    assert!(decoded.samples < 4000);
}

#[test]
fn refuses_what_it_doesnt_decode_as_unsupported() {
    // HE-AAC; PCM in MP4's own sample entry; a stream a file doesn't have.
    for (name, stream) in [
        ("aac-he.m4a", None),
        ("pcm.mp4", None),
        ("flac.flac", Some(1)),
    ] {
        let refused = decode(name, stream).unwrap_err();
        assert!(
            matches!(refused, Error::Unsupported { .. }),
            "{name}: {refused:?}"
        );
    }
    let empty: &[u8] = &[];
    assert!(matches!(
        each_block(empty, None, &Limits::default(), |_, _| Ok(
            ControlFlow::Continue(())
        )),
        Err(Error::Unsupported { .. } | Error::Truncated { .. })
    ));
}

#[test]
fn refuses_he_aac_until_its_jobs_follow_it() {
    let he = |name: &str| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-aac/tests/files")
            .join(name)
    };
    let refused = |data: &[u8]| {
        let got = each_block(data, None, &Limits::default(), |_, _| {
            Ok(ControlFlow::Continue(()))
        });
        matches!(got, Err(Error::Unsupported { .. }))
    };
    // Raw ADTS, which no probe sees: the decoder decides SBR from the first frame. Also from
    // the second frame on, whose SBR data has no header.
    let adts = std::fs::read(he("at-he-mono-44k-chirp.aac")).unwrap();
    let first =
        usize::from(adts[3] & 3) << 11 | usize::from(adts[4]) << 3 | usize::from(adts[5] >> 5);
    assert!(refused(&adts));
    assert!(refused(&adts[first..]));
    // In MP4, Matroska and a transport stream.
    for path in [
        he("at-he-mono-44k-chirp.m4a"),
        he("at-he-stereo-48k-clicks.mka"),
        path("aac-he-mono.ts"),
    ] {
        assert!(refused(&std::fs::read(&path).unwrap()), "{path:?}");
    }
}

#[test]
fn refuses_opus_mapping_families_it_doesnt_decode() {
    // The family-255 file's header, its family made 2 (ambisonics) and 3, in Matroska's codec
    // private data.
    let clean = std::fs::read(path("opus-255.mka")).unwrap();
    let head = clean.windows(8).position(|w| w == b"OpusHead").unwrap();
    for family in [2, 3] {
        let mut data = clean.clone();
        data[head + 18] = family;
        let refused = each_block(data.as_slice(), None, &Limits::default(), |_, _| {
            Ok(ControlFlow::Continue(()))
        })
        .unwrap_err();
        assert!(
            matches!(refused, Error::Unsupported { .. }),
            "{family}: {refused:?}"
        );
    }
}

#[test]
fn steps_over_damage_in_a_raw_stream() {
    let clean = std::fs::read(path("ac3.ac3")).unwrap();
    // The file's frames are 1,152 bytes (192 kbit/s at 32 kHz); junk, with sync words in it,
    // goes after the second.
    let mut damaged = clean[..2304].to_vec();
    damaged.extend([0x0B, 0x77, 0xFF, 0x00, 0x12].repeat(20));
    damaged.extend(&clean[2304..]);
    let mut samples = 0;
    let decoded = each_block(damaged.as_slice(), None, &Limits::default(), |audio, _| {
        samples += audio.len() as u64;
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!((decoded.samples, samples), (16_896, 16_896));
}
