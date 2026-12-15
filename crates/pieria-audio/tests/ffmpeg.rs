//! Every container and codec `pieria-audio` decodes, against what ffmpeg decoded from the same
//! files (`tests/files/make.sh` made both): the same samples per channel, which is what its
//! filters measure.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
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
    assert_eq!(files.len(), 72);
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
            "truehd" => Codec::TrueHd,
            _ => Codec::Dts,
        };
        // A raw E-AC-3 stream is told from AC-3 only by its frames; MP4 names MP3 only as
        // MPEG-1 audio, of any layer, which ffprobe calls MP3 whatever the layer.
        match name.as_str() {
            "eac3.eac3" => {}
            "mp2.mp4" => assert_eq!(decoded.codec, Codec::Mp3),
            _ => assert_eq!(decoded.codec, codec, "{name}"),
        }
    }
}

#[test]
fn decodes_mp3_below_32_khz_from_mp4() {
    // MPEG-2 audio's object type, 0x69: ffprobe names it MP3, and ffmpeg decodes 11,025
    // samples from it.
    let (decoded, counted) = decode("mp3-22k.mp4", None).unwrap();
    assert_eq!(decoded.codec, Codec::Mp3);
    assert_eq!((decoded.samples, counted), (11_025, 11_025));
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
fn decodes_blu_ray_lpcm_7_1_to_the_speakers_ffmpeg_gives() {
    use pieria_probe::speakers::{C, L, LFE1, LSR, LSS, R, RSR, RSS};
    // The channels come as stored, each with its speaker: the back pair beside the side pair
    // are the rear surrounds, as in 7.0.
    let speakers = [L, R, C, LSS, LSR, RSR, RSS, LFE1];
    // Each source channel held its own level, 1/16 to 8/16 of full scale: ffmpeg decodes the
    // 16-bit file to FL 1, FR 2, FC 3, LFE 4, BL 5, BR 6, SL 7 and SR 8, 960 samples each.
    // Each stored channel of the 24-bit file was given its level by its place, 1 to 8, and
    // ffmpeg decodes it to FL 1, FR 2, FC 3, LFE 8, BL 5, BR 6, SL 4 and SR 7, 1080 samples
    // each.
    for (name, levels, sixteenth, samples) in [
        ("pcm-7.1.m2ts", [1, 2, 3, 7, 5, 6, 8, 4], 1 << 11, 960),
        ("pcm-7.1-24.m2ts", [1, 2, 3, 4, 5, 6, 7, 8], 1 << 19, 1080),
    ] {
        let file = std::fs::File::open(path(name)).unwrap();
        let decoded = each_block(&file, None, &Limits::default(), |audio, given| {
            let Audio::Int(block) = audio else {
                panic!("Blu-ray LPCM gives integers");
            };
            assert_eq!(given, speakers, "{name}");
            for (channel, level) in levels.iter().enumerate() {
                let samples = block.channel(channel).unwrap();
                assert!(
                    samples.iter().all(|&s| s == level * sixteenth),
                    "{name}, channel {channel}"
                );
            }
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert_eq!(decoded.samples, samples, "{name}");
    }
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
    // PCM in MP4's own sample entry; a stream a file doesn't have.
    for (name, stream) in [("pcm.mp4", None), ("flac.flac", Some(1))] {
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

/// The samples per channel a damaged copy decodes to, or its error.
fn decoded(data: &[u8]) -> Result<u64, Error> {
    each_block(data, None, &Limits::default(), |_, _| {
        Ok(ControlFlow::Continue(()))
    })
    .map(|d| d.samples)
}

/// The payloads of an ADTS stream's frames.
fn adts_payloads(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Ok(h) = pieria_headers::aac::parse_adts(&data[at..]) {
        out.push(&data[at + h.header_size..at + h.frame_length]);
        at += h.frame_length;
    }
    out
}

#[test]
fn damage_never_reads_as_unsupported() {
    // Four bytes zeroed anywhere past the first header, which tells the file's kind, in ADTS,
    // LC and HE-AAC: the scan for the next frame meets false syncs and broken frames, which
    // may look unsupported but are only damage.
    for name in ["aac.aac", "aac-he.aac"] {
        let clean = std::fs::read(path(name)).unwrap();
        for at in (7..clean.len() - 4).step_by(29) {
            let mut damaged = clean.clone();
            damaged[at..at + 4].fill(0);
            assert!(decoded(&damaged).is_ok_and(|n| n > 0), "{name} at {at}");
        }
    }
    // Each AAC frame's payload in turn damaged to read as an empty program configuration,
    // in ADTS (LC, HE-AAC, and quad by a program in its first frame) and in MP4 (quad by a
    // program in its config): the frame is stepped over, the stream not ended or refused, as
    // ffmpeg steps over it. Quad's first ADTS frame holds its program: without it no frame
    // decodes, and the stream is invalid, as ffmpeg decodes nothing of it.
    for name in ["aac.aac", "aac-he.aac", "aac-quad.aac", "aac-quad.m4a"] {
        let clean = std::fs::read(path(name)).unwrap();
        let adts = std::fs::read(path(&name.replace(".m4a", ".aac"))).unwrap();
        let payloads = adts_payloads(&adts);
        let whole = decoded(&clean).unwrap();
        // A frame's samples per channel, twice the core's with SBR.
        let frame = if name.contains("-he") { 2048 } else { 1024 };
        // MP4's first sample is ADTS's first payload without its program.
        let skip = usize::from(name.ends_with(".m4a"));
        for (i, payload) in payloads.iter().enumerate().skip(skip) {
            let at = clean
                .windows(payload.len())
                .position(|w| w == *payload)
                .unwrap();
            let mut damaged = clean.clone();
            damaged[at..at + payload.len()].fill(0);
            damaged[at] = 0xA0;
            let got = decoded(&damaged);
            if i == 0 && name == "aac-quad.aac" {
                assert!(matches!(got, Err(Error::Invalid { .. })), "{name}: {got:?}");
            } else {
                // One frame fewer: less in MP4's last frame, which its edit list trims.
                let last = i + 1 == payloads.len();
                let lost = got.map(|n| whole - n);
                assert!(
                    lost.as_ref()
                        .is_ok_and(|&n| n == frame || (skip == 1 && last && n < frame)),
                    "{name} frame {i}: lost {lost:?}"
                );
            }
        }
    }
    // A transport stream packet lost anywhere.
    for name in ["aac.ts", "mp3.ts", "aac-he-mono.ts"] {
        let clean = std::fs::read(path(name)).unwrap();
        for packet in 0..clean.len() / 188 {
            let damaged = [&clean[..packet * 188], &clean[(packet + 1) * 188..]].concat();
            assert!(
                decoded(&damaged).is_ok_and(|n| n > 0),
                "{name} without packet {packet}"
            );
        }
    }
    // Two MPEG audio files joined, the second starting with an ID3v2 tag whose picture holds
    // bytes that read as an MPEG 2.5 layer III frame header of a free format, which isn't
    // decoded. (MP2, as an MP3 file is trimmed to its own Info frame's length.)
    let mp3 = std::fs::read(path("mp2.mp2")).unwrap();
    let alone = decoded(&mp3).unwrap();
    let mut picture = b"APIC".to_vec();
    picture.extend(40u32.to_be_bytes());
    picture.extend([0, 0, 0]);
    picture.extend(b"image/jpeg\0\x03\0");
    picture.extend([0xFF, 0xD8, 0xFF, 0xE2, 0x0C, 0x58]);
    picture.resize(50, 0x11);
    let mut joined = mp3.clone();
    joined.extend(b"ID3\x03\0\0\0\0\0");
    joined.push(u8::try_from(picture.len()).unwrap());
    joined.extend(&picture);
    joined.extend(&mp3);
    let both = decoded(&joined);
    assert!(
        both.as_ref().is_ok_and(|&n| n > alone),
        "two joined MP2 files: {both:?}, {alone}"
    );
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

#[test]
fn counts_aac_past_65535_hz_at_the_tracks_time_scale() {
    // ffmpeg decodes 10,849 samples, its edit list's length; counted at the description's
    // 44,100 Hz, the edit's end fell half a sample out and one more came out.
    let (decoded, counted) = decode("aac-88200.m4a", None).unwrap();
    assert_eq!((decoded.samples, counted), (10_849, 10_849));
    // At 96 kHz, the description says 48,000; ffmpeg decodes 11,851.
    let (decoded, counted) = decode("aac-96000.m4a", None).unwrap();
    assert_eq!((decoded.samples, counted), (11_851, 11_851));
}

#[test]
fn counts_a_48_khz_track_at_a_90_khz_time_scale_at_48_khz() {
    // The description's 48,000 isn't 90,000 halved into 16 bits, so it counts: the edit's 480
    // ticks of priming are 256 samples and its 45,000 ticks 24,000.
    let (decoded, counted) = decode("ac3-90k.mp4", None).unwrap();
    assert_eq!((decoded.samples, counted), (24_000, 24_000));
    let mut rate = 0;
    let file = std::fs::File::open(path("ac3-90k.mp4")).unwrap();
    each_block(&file, None, &Limits::default(), |audio, _| {
        rate = match audio {
            Audio::Int(b) => b.sample_rate,
            Audio::Float(b) => b.sample_rate,
        };
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(rate, 48_000);
}
