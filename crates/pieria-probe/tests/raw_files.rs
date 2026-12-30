//! Describes files that are one audio stream without a container, made by the `make.sh` scripts
//! of the crates that decode them, and checks each field against what ffprobe reports for the
//! same file, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "these files have no video for common::video")]
mod common;

use common::{audio, report};
use pieria_core::Limits;
use pieria_probe::speakers::{C, L, LC, LFE1, LS, LSS, R, RC, RS, RSS};
use pieria_probe::{AudioProfile, Codec, Container, Report, probe};

/// The one stream's codec, rate, channels, speakers and depth, and the file's length.
type Summary = (
    Codec,
    Option<u32>,
    Option<u32>,
    Option<u32>,
    Option<u8>,
    Option<u64>,
);

/// [`Summary`] of `r`, which must hold one stream and start at 0.
fn summary(r: &Report) -> Summary {
    assert_eq!(r.streams.len(), 1);
    assert_eq!(r.start_ns, Some(0));
    let a = audio(r, 0);
    (
        r.streams[0].codec.clone(),
        a.sample_rate,
        a.channels,
        a.speakers,
        a.bit_depth,
        r.duration_ns,
    )
}

const MS: u64 = 1_000_000;

#[test]
fn flac_files_by_their_stream_info() {
    // ffprobe: flac, 8000 Hz, stereo, 16 bits, 0.500000 s.
    let r = report("pieria-audio", "flac.flac");
    assert_eq!(r.container, Container::Flac);
    let s = (
        Codec::Flac,
        Some(8000),
        Some(2),
        Some(L | R),
        Some(16),
        Some(500 * MS),
    );
    assert_eq!(summary(&r), s);
    // ffprobe: flac, 8000 Hz, mono, 16 bits, 0.200000 s, after an ID3v2 tag.
    let r = report("pieria-probe", "tags-taggers.flac");
    let s = (
        Codec::Flac,
        Some(8000),
        Some(1),
        Some(C),
        Some(16),
        Some(200 * MS),
    );
    assert_eq!(summary(&r), s);
}

#[test]
fn wav_and_aiff_files_by_their_headers() {
    // ffprobe: wav, pcm_s16le, 8000 Hz, 5.1, 16 bits, 0.500000 s.
    let r = report("pieria-audio", "pcm.wav");
    assert_eq!(r.container, Container::Wave);
    let five_one = L | R | C | LFE1 | LS | RS;
    let s = (
        Codec::Pcm,
        Some(8000),
        Some(6),
        Some(five_one),
        Some(16),
        Some(500 * MS),
    );
    assert_eq!(summary(&r), s);
    // ffprobe: wav (RF64), pcm_s24le, 8000 Hz, stereo, 24 bits, 0.500000 s.
    let r = report("pieria-audio", "pcm-rf64.wav");
    assert_eq!(r.container, Container::Wave);
    assert_eq!(summary(&r).4, Some(24));
    // ffprobe: aiff, pcm_f32be, 8000 Hz, 2 channels, 32 bits, 0.500000 s.
    let r = report("pieria-audio", "pcm-float.aifc");
    assert_eq!(r.container, Container::Aiff);
    let s = (
        Codec::Pcm,
        Some(8000),
        Some(2),
        Some(L | R),
        Some(32),
        Some(500 * MS),
    );
    assert_eq!(summary(&r), s);
}

#[test]
fn wavpack_files_by_their_first_block() {
    // ffprobe: wv, wavpack, 8000 Hz, 5.1, 16 bits, 0.500000 s.
    let r = report("pieria-audio", "wavpack.wv");
    assert_eq!(r.container, Container::WavPack);
    let five_one = L | R | C | LFE1 | LS | RS;
    let s = (
        Codec::WavPack,
        Some(8000),
        Some(6),
        Some(five_one),
        Some(16),
        Some(500 * MS),
    );
    assert_eq!(summary(&r), s);
    // ffprobe: 8000 Hz, 7.1(wide), 16 bits, 0.050000 s: its back pair alone is the
    // surrounds, and its front pair of centre the speakers between the centre and the front
    // pair, as WAV's mask maps them.
    let r = report("pieria-wavpack", "wide.wv");
    let wide = L | R | C | LFE1 | LS | RS | LC | RC;
    let s = (
        Codec::WavPack,
        Some(8000),
        Some(8),
        Some(wide),
        Some(16),
        Some(50 * MS),
    );
    assert_eq!(summary(&r), s);
    // ffprobe: 8000 Hz, mono, 8 bits; float, 32 bits.
    assert_eq!(summary(&report("pieria-wavpack", "mono8.wv")).4, Some(8));
    assert_eq!(
        summary(&report("pieria-audio", "wavpack-float.wv")).4,
        Some(32)
    );
}

#[test]
fn musepack_files_by_their_header() {
    // ffprobe names them musepack8 and musepack7 and gives the same rates and channels, but their
    // lengths in whole packets: these are the headers' samples.
    let lasts = |samples: u64, rate: u64| Some(samples * 1_000_000_000 / rate);
    let stereo = Some(L | R);
    for (name, rate, channels, speakers, samples) in [
        ("standard.mpc", 44100, 2, stereo, 8820),
        ("mono.mpc", 48000, 1, Some(C), 9600),
        ("cut.mpc", 44100, 2, stereo, 5000),
        ("sv7.mpc", 44100, 2, stereo, 8735),
        // After an ID3v2 tag, where ffprobe finds none.
        ("sv7-gain.mpc", 32000, 2, stereo, 1153),
    ] {
        let r = report("pieria-mpc", name);
        assert_eq!((r.container, r.start_ns), (Container::Musepack, Some(0)));
        let expected = (
            Codec::Musepack,
            Some(rate),
            Some(channels),
            speakers,
            None,
            lasts(samples, rate.into()),
        );
        assert_eq!(summary(&r), expected, "{name}");
    }
    let r = report("pieria-mpc", "odd.mpc");
    let tags: Vec<_> = r.tags.iter().map(|(n, v)| (&n[..], &v[..])).collect();
    assert_eq!(
        tags,
        [
            ("artist", "Somebody"),
            ("title", "A title"),
            ("year", "2001")
        ]
    );
}

#[test]
fn monkeys_audio_files_by_their_header() {
    // ffprobe: ape, 44100 Hz, stereo, 16 bits, 0.050000 s, and 900 samples at 44100 Hz from a
    // file of version 3.93.
    let stereo = |ns| {
        (
            Codec::Ape,
            Some(44100),
            Some(2),
            Some(L | R),
            Some(16),
            Some(ns),
        )
    };
    let r = report("pieria-ape", "stereo16-2.ape");
    assert_eq!((r.container, r.start_ns), (Container::Ape, Some(0)));
    assert_eq!(summary(&r), stereo(50 * MS));
    assert_eq!(
        summary(&report("pieria-ape", "v393-1.ape")),
        stereo(20_408_163)
    );
    // Its APE tag, as ffprobe names it but for the letter case.
    let r = report("pieria-ape", "tagged.ape");
    let tags: Vec<_> = r.tags.iter().map(|(n, v)| (&n[..], &v[..])).collect();
    assert_eq!(
        tags,
        [
            ("album", "An Album"),
            ("artist", "An Artist"),
            ("genre", "Test"),
            ("title", "A Title"),
            ("track", "3/9"),
            ("year", "2003"),
        ]
    );
    // ffprobe doesn't describe these: more channels than two, as the WAV header kept says, 32
    // bits, and a file that starts with an ID3v2 tag, here with zeros after it that the tag's
    // size doesn't count.
    let r = report("pieria-ape", "six32-2.ape");
    let s = summary(&r);
    assert_eq!(s.3, Some(L | R | C | LFE1 | LS | RS));
    assert_eq!(s.4, Some(32));
    let r = report("pieria-ape", "wrapped.ape");
    assert_eq!(summary(&r), stereo(50 * MS));
    assert_eq!(r.tags.get("title").map(String::as_str), Some("Some title"));
}

#[test]
fn mpeg_audio_files_by_their_info_frame_or_their_frames() {
    // ffprobe: mp3, 32000 Hz, stereo, 0.500000 s, trimmed as its LAME tag says.
    let r = report("pieria-audio", "mp3.mp3");
    assert_eq!(r.container, Container::Mp3);
    let s = (
        Codec::Mp3,
        Some(32000),
        Some(2),
        Some(L | R),
        None,
        Some(500 * MS),
    );
    assert_eq!(summary(&r), s);
    // ffprobe: mp3 (format), mp2, 48000 Hz, stereo, 0.504000 s: 21 frames of 1152 samples.
    let r = report("pieria-audio", "mp2.mp2");
    assert_eq!(r.container, Container::Mp3);
    let s = (
        Codec::Mp2,
        Some(48000),
        Some(2),
        Some(L | R),
        None,
        Some(504 * MS),
    );
    assert_eq!(summary(&r), s);
    // ffprobe: 8000 Hz, mono, 0.200000 s, after an ID3v2 tag.
    let r = report("pieria-probe", "tags.mp3");
    assert_eq!(summary(&r).5, Some(200 * MS));
    // ffprobe: 24000 Hz, mono, 0.600000 s, variable bit rate.
    let r = report("pieria-mp3", "mono-24k-vbr.mp3");
    assert_eq!(summary(&r).5, Some(600 * MS));
}

#[test]
fn adts_streams_by_their_first_frames() {
    // ffprobe: aac, LC, 32000 Hz, 5.1, 0.544004 s, estimated from the bit rate; its 17 frames
    // of 1024 samples last 0.544 s.
    let r = report("pieria-audio", "aac.aac");
    assert_eq!(r.container, Container::Adts);
    let s = (
        Codec::Aac,
        Some(32000),
        Some(6),
        Some(L | R | C | LS | RS | LFE1),
        None,
        Some(544 * MS),
    );
    assert_eq!(summary(&r), s);
    assert_eq!(audio(&r, 0).profile, Some(AudioProfile::AacLc));
    // ffprobe: HE-AAC, 44100 Hz, stereo; HE-AACv2 likewise.
    let r = report("pieria-audio", "aac-he.aac");
    assert_eq!(audio(&r, 0).profile, Some(AudioProfile::HeAac));
    assert_eq!(summary(&r).1, Some(44100));
    let r = report("pieria-audio", "aac-hev2.aac");
    assert_eq!(audio(&r, 0).profile, Some(AudioProfile::HeAacV2));
    assert_eq!(summary(&r).2, Some(2));
}

#[test]
fn dolby_and_dts_streams_by_their_first_frame() {
    // ffprobe: ac3, 32000 Hz, 5.1(side), 0.528000 s.
    let r = report("pieria-audio", "ac3.ac3");
    assert_eq!(r.container, Container::Ac3);
    let side = L | R | C | LFE1 | LS | RS;
    let s = (
        Codec::Ac3,
        Some(32000),
        Some(6),
        Some(side),
        None,
        Some(528 * MS),
    );
    assert_eq!(summary(&r), s);
    // ffprobe: eac3, 32000 Hz, 5.1(side), 0.528000 s.
    let r = report("pieria-audio", "eac3.eac3");
    assert_eq!(r.container, Container::Eac3);
    let s = (
        Codec::Eac3,
        Some(32000),
        Some(6),
        Some(side),
        None,
        Some(528 * MS),
    );
    assert_eq!(summary(&r), s);
    assert_eq!(audio(&r, 0).atmos, Some(false));
    // ffprobe: eac3, 7.1, 0.160478 s, estimated; ffmpeg decodes 7680 samples at 48 kHz, which
    // its independent frames hold, the dependent frames adding channels, not samples.
    let r = report("pieria-ac3", "crafted-7.1.eac3");
    let s = summary(&r);
    assert_eq!((s.0, s.2, s.5), (Codec::Eac3, Some(8), Some(160 * MS)));
    // ffprobe: 0.139944 s, estimated; ffmpeg decodes 6144 samples at 48 kHz, in frames of one
    // block each.
    let r = report("pieria-ac3", "crafted-1-block.eac3");
    assert_eq!(summary(&r).5, Some(128 * MS));
    // ffprobe: dts, DTS, 8000 Hz, 5.1(side), 2.048000 s.
    let r = report("pieria-audio", "dts.dts");
    assert_eq!(r.container, Container::Dts);
    assert_eq!(audio(&r, 0).profile, Some(AudioProfile::Dts));
    let s = summary(&r);
    assert_eq!(
        (s.0, s.1, s.2, s.5),
        (Codec::Dts, Some(8000), Some(6), Some(2048 * MS))
    );
}

#[test]
fn truehd_streams_by_their_first_access_unit_without_a_length() {
    // ffprobe: truehd, 96000 Hz, 5.1(side), 24 bits, no duration.
    let r = report("pieria-truehd", "surround24.thd");
    assert_eq!(r.container, Container::TrueHd);
    let side = L | R | C | LFE1 | LS | RS;
    let s = (
        Codec::TrueHd,
        Some(96000),
        Some(6),
        Some(side),
        Some(24),
        None,
    );
    assert_eq!(summary(&r), s);
    // 5.1(side) is the surrounds, not the side surrounds of a 7.1 layout.
    assert_eq!(summary(&r).3.unwrap() & (LSS | RSS), 0);
    // ffprobe: 44100 Hz, mono.
    let r = report("pieria-truehd", "mono44.thd");
    assert_eq!(summary(&r).3, Some(C));
    assert_eq!(audio(&r, 0).atmos, Some(false));
}

fn file_bytes(crate_name: &str, name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_name)
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

#[test]
fn a_blu_ray_stream_starting_like_an_ac3_frame_stays_a_transport_stream() {
    // Its first two bytes, the 4-byte prefix's clock, made AC-3's sync word.
    let mut data = file_bytes("pieria-probe", "vc1-advanced.m2ts");
    data[..2].copy_from_slice(&[0x0B, 0x77]);
    let r = probe(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(r.container, Container::MpegTs);
    assert_eq!(r.streams[0].codec, Codec::Vc1);
}

#[test]
fn an_ac3_stream_whose_fifth_byte_is_a_transport_packets_sync_is_ac3() {
    // ffprobe: ac3, 44100 Hz, mono. Cut to start at its second frame, whose fifth byte is 0x47.
    let data = file_bytes("pieria-probe", "ac3-44k-56.ac3");
    let second = (1..data.len())
        .find(|&i| data[i..].starts_with(&[0x0B, 0x77]))
        .unwrap();
    assert_eq!(data[second + 4], 0x47);
    let r = probe(&data[second..], &Limits::default()).unwrap();
    assert_eq!(r.container, Container::Ac3);
    assert_eq!(audio(&r, 0).sample_rate, Some(44100));
}
