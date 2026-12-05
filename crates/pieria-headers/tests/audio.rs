//! Reads the audio files `tests/files/make.sh` made with ffmpeg and Apple's encoders: AC-3,
//! E-AC-3 and DTS frame headers against ffprobe, with frame sizes chained to the file's end; the
//! `dac3` and `dec3` boxes against the first frame they describe; and Opus's and FLAC's headers
//! from MP4, Matroska and a FLAC file against ffprobe; and AAC's setup data, learned by
//! observation (`docs/observations/aac-setup-data.md`), across MP4, ADTS and Matroska.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_headers::aac::{parse_adts, parse_audio_specific_config};
use pieria_headers::ac3::{SyncFrame, channel_count, parse_dac3, parse_syncframe};
use pieria_headers::dts::{DtsKind, describe};
use pieria_headers::eac3::{parse_dec3, program};
use pieria_headers::esds::parse_esds;
use pieria_headers::{flac, opus, truehd};
use pieria_mp4::SampleSizes;

fn read(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// Every frame in a raw stream, checking each starts where the one before ended and the last
/// ends at the end of the file.
fn frames(data: &[u8]) -> Vec<SyncFrame> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        let f = parse_syncframe(&data[pos..]).unwrap();
        pos += f.size();
        out.push(f);
    }
    assert_eq!(pos, data.len(), "frame sizes chain to the end");
    out
}

/// A Matroska file's first track's codec private data.
fn codec_private(name: &str) -> Vec<u8> {
    let mkv = pieria_mkv::read(&read(name), &Limits::default()).unwrap();
    mkv.tracks[0].codec_private.clone()
}

/// An MP4 file's audio sample entry atom of `kind`, and the first sample's bytes onwards.
fn mp4(name: &str, kind: [u8; 4]) -> (Vec<u8>, Vec<u8>) {
    let data = read(name);
    let movie = pieria_mp4::read(&data, &Limits::default()).unwrap();
    let track = &movie.tracks[0];
    let atom = track.entries[0]
        .extra
        .iter()
        .find(|a| a.kind.bytes() == kind)
        .unwrap();
    let first = usize::try_from(track.sample_tables.chunk_offsets[0]).unwrap();
    (atom.data.clone(), data[first..].to_vec())
}

#[test]
fn ac3_5_1_frames_agree_with_ffprobe() {
    // ffprobe: ac3, 48000 Hz, 6 channels, 5.1(side), 384000 b/s
    for f in frames(&read("ac3-5.1.ac3")) {
        let SyncFrame::Ac3(f) = f else { panic!() };
        assert_eq!((f.sample_rate, f.bit_rate, f.size), (48_000, 384, 1536));
        assert_eq!((f.bsid, f.acmod, f.lfe), (8, 7, true));
        assert_eq!(channel_count(f.locations()), 6);
    }
}

#[test]
fn eac3_frames_with_mixing_and_informational_metadata_agree_with_ffprobe() {
    // ffprobe: eac3, 48000 Hz, 6 channels, 5.1(side), 384000 b/s. Every header has mixing and
    // informational metadata, which must be stepped over to reach the additional information.
    let data = read("eac3-metadata.eac3");
    for f in frames(&data) {
        let SyncFrame::Eac3(f) = f else { panic!() };
        assert_eq!((f.stream_type, f.sample_rate, f.blocks), (0, 48_000, 6));
        assert_eq!(
            (f.acmod, f.lfe, f.bsid, f.bit_rate()),
            (7, true, 16, 384_000)
        );
        assert_eq!((f.additional_info_read, f.joc), (true, None));
    }
    let p = program(&data).unwrap();
    assert_eq!(
        (channel_count(p.locations), p.dependents, p.joc),
        (6, 0, None)
    );
}

#[test]
fn dac3_agrees_with_the_frames_it_describes() {
    // ffprobe: ac3, 44100 Hz, stereo, 192000 b/s
    let (atom, samples) = mp4("ac3-stereo.mp4", *b"dac3");
    let c = parse_dac3(&atom).unwrap();
    let SyncFrame::Ac3(f) = parse_syncframe(&samples).unwrap() else {
        panic!()
    };
    assert_eq!((c.sample_rate, c.bit_rate), (44_100, 192));
    assert_eq!(
        (c.sample_rate, c.bsid, c.bsmod),
        (f.sample_rate, f.bsid, f.bsmod)
    );
    assert_eq!((c.acmod, c.lfe, c.bit_rate), (f.acmod, f.lfe, f.bit_rate));
    assert_eq!(channel_count(c.locations()), 2);
}

#[test]
fn dec3_agrees_with_the_frames_it_describes() {
    // ffprobe: eac3, 48000 Hz, 6 channels, 384000 b/s
    let (atom, samples) = mp4("eac3-5.1.mp4", *b"dec3");
    let c = parse_dec3(&atom).unwrap();
    let SyncFrame::Eac3(f) = parse_syncframe(&samples).unwrap() else {
        panic!()
    };
    assert_eq!((c.data_rate, c.substreams.len(), c.joc), (384, 1, None));
    assert_eq!(u64::from(c.data_rate) * 1000, f.bit_rate());
    let s = c.substreams[0];
    assert_eq!(
        (s.sample_rate, s.bsid, s.acmod, s.lfe),
        (f.sample_rate, f.bsid, f.acmod, f.lfe)
    );
    assert_eq!((s.dependents, s.chan_loc), (0, None));
    assert_eq!(channel_count(s.locations()), 6);
}

#[test]
fn dts_5_1_core_frames_agree_with_ffprobe() {
    // ffprobe: dts, profile DTS, 48000 Hz, 6 channels, 5.1(side), 768000 b/s
    let data = read("dts-5.1.dts");
    let mut pos = 0;
    while pos < data.len() {
        let f = describe(&data[pos..]).unwrap();
        assert_eq!((f.kind(), f.substream.is_none()), (DtsKind::Core, true));
        let c = f.core.unwrap();
        assert_eq!(
            (c.sample_rate, c.bit_rate, c.samples),
            (48_000, Some(768), 512)
        );
        assert_eq!((c.amode, c.lfe, c.channels), (9, true, Some(6)));
        pos += f.size();
    }
    assert_eq!(pos, data.len(), "frame sizes chain to the end");
}

#[test]
fn dts_stereo_in_mp4_agrees_with_ffprobe() {
    // ffprobe: dts in an mp4a entry, profile DTS, 44100 Hz, stereo, 384000 b/s
    let data = read("dts-stereo.mp4");
    let movie = pieria_mp4::read(&data, &Limits::default()).unwrap();
    let first = usize::try_from(movie.tracks[0].sample_tables.chunk_offsets[0]).unwrap();
    let c = describe(&data[first..]).unwrap().core.unwrap();
    assert_eq!((c.sample_rate, c.bit_rate), (44_100, Some(384)));
    assert_eq!((c.amode, c.lfe, c.channels), (2, false, Some(2)));
}

#[test]
fn opus_headers_from_matroska_ffmpeg_and_apple_agree_with_ffprobe() {
    // ffprobe: opus, 48000 Hz, 6 channels, 5.1. Matroska's codec private data is OpusHead.
    let c = opus::parse_opus_head(&codec_private("opus-5.1.mkv")).unwrap();
    let m = c.mapping.unwrap();
    assert_eq!((c.channels, c.mapping_family, c.pre_skip), (6, 1, 312));
    assert_eq!(
        (m.streams, m.coupled, m.map),
        (4, 2, vec![0, 4, 1, 2, 3, 5])
    );

    // ffprobe: opus, 48000 Hz, stereo, from ffmpeg's and Apple's MP4 muxers.
    for name in ["opus-stereo.mp4", "opus-apple.mp4"] {
        let (atom, _) = mp4(name, *b"dOps");
        let c = opus::parse_dops(&atom).unwrap();
        assert_eq!(
            (c.channels, c.mapping_family, c.mapping),
            (2, 0, None),
            "{name}"
        );
        assert_eq!((c.pre_skip, c.output_gain), (312, 0), "{name}");
    }
}

#[test]
fn a_flac_files_metadata_ends_where_its_first_frame_starts() {
    // ffprobe: flac, 44100 Hz, stereo, 16 bits, 0.1 s
    let data = read("flac-stereo.flac");
    let s = flac::parse_header(&data).unwrap();
    assert_eq!(
        (s.sample_rate, s.channels, s.bits_per_sample),
        (44_100, 2, 16)
    );
    assert_eq!(s.total_samples, Some(4410));
    let mut end = 4;
    let mut kinds = Vec::new();
    for b in flac::blocks(&data[4..]) {
        let b = b.unwrap();
        kinds.push(b.kind);
        end += 4 + b.data.len();
    }
    assert_eq!(kinds[0], flac::STREAMINFO);
    // A frame starts with the 15-bit sync code 0b111111111111100 (RFC 9639, 9.1).
    assert_eq!(u16::from_be_bytes([data[end], data[end + 1]]) >> 1, 0x7FFC);
}

#[test]
fn flac_headers_from_matroska_ffmpeg_and_apple_agree_with_ffprobe() {
    // ffprobe: flac, 44100 Hz, stereo, 24 bits
    let s = flac::parse_header(&codec_private("flac-24.mkv")).unwrap();
    assert_eq!(
        (s.sample_rate, s.channels, s.bits_per_sample),
        (44_100, 2, 24)
    );
    // ffprobe: flac, 48000 Hz, 6 channels, 24 bits, 4800 samples
    let s = flac::parse_dfla(&mp4("flac-5.1.mp4", *b"dfLa").0).unwrap();
    assert_eq!(
        (s.sample_rate, s.channels, s.bits_per_sample),
        (48_000, 6, 24)
    );
    assert_eq!(s.total_samples, Some(4800));
    // ffprobe: flac, 44100 Hz, stereo, 16 bits, from Apple's encoder and muxer
    let s = flac::parse_dfla(&mp4("flac-apple.mp4", *b"dfLa").0).unwrap();
    assert_eq!(
        (s.sample_rate, s.channels, s.bits_per_sample),
        (44_100, 2, 16)
    );
}

/// Every sample of an MP4 file's first track, through its sample tables.
fn samples(name: &str) -> Vec<Vec<u8>> {
    let data = read(name);
    let movie = pieria_mp4::read(&data, &Limits::default()).unwrap();
    let t = &movie.tracks[0].sample_tables;
    let size = |i: usize| match &t.sizes {
        SampleSizes::Constant { size, .. } => usize::try_from(*size).unwrap(),
        SampleSizes::Each(sizes) => usize::try_from(sizes[i]).unwrap(),
    };
    let mut out = Vec::new();
    for (c, &offset) in t.chunk_offsets.iter().enumerate() {
        let chunk = u32::try_from(c + 1).unwrap();
        let run = t
            .chunks
            .iter()
            .rev()
            .find(|r| r.first_chunk <= chunk)
            .unwrap();
        let mut at = usize::try_from(offset).unwrap();
        for _ in 0..run.samples_per_chunk {
            let n = size(out.len());
            out.push(data[at..at + n].to_vec());
            at += n;
        }
    }
    out
}

/// The AudioSpecificConfig in an MP4 file's esds box, checking the box's other fields.
fn esds_config(name: &str) -> Vec<u8> {
    let e = parse_esds(&mp4(name, *b"esds").0).unwrap();
    assert_eq!((e.object_type, e.stream_type), (0x40, 5), "{name}");
    e.decoder_specific_info.unwrap()
}

#[test]
fn aac_lc_agrees_across_mp4_adts_and_matroska() {
    // ffprobe: aac, LC, 44100 Hz, stereo, for all three, made with the same settings.
    let config = esds_config("aac-stereo.mp4");
    let c = parse_audio_specific_config(&config).unwrap();
    assert_eq!(
        (c.object_type, c.sample_rate, c.channels),
        (2, 44_100, Some(2))
    );
    assert_eq!((c.sbr_sample_rate, c.ps), (None, false));
    assert_eq!(
        codec_private("aac-stereo.mkv"),
        config,
        "Matroska's is the same bytes"
    );

    // ffmpeg writes the samples' own average bit rate.
    let data = read("aac-stereo.mp4");
    let movie = pieria_mp4::read(&data, &Limits::default()).unwrap();
    let track = &movie.tracks[0];
    let bytes: usize = samples("aac-stereo.mp4").iter().map(Vec::len).sum();
    let measured = bytes as u64 * 8 * u64::from(track.timescale) / track.media_duration;
    let e = parse_esds(&mp4("aac-stereo.mp4", *b"esds").0).unwrap();
    assert!(
        u64::from(e.avg_bit_rate).abs_diff(measured) <= 1,
        "{} {measured}",
        e.avg_bit_rate
    );

    // Each ADTS frame's payload is the MP4 sample, and the frames chain to the file's end.
    let adts = read("aac-stereo.aac");
    let mp4_samples = samples("aac-stereo.mp4");
    let mut pos = 0;
    for sample in &mp4_samples {
        let h = parse_adts(&adts[pos..]).unwrap();
        assert_eq!(
            (h.object_type, h.sample_rate, h.channels),
            (2, 44_100, Some(2))
        );
        assert_eq!(
            &adts[pos + h.header_size..pos + h.frame_length],
            sample.as_slice()
        );
        pos += h.frame_length;
    }
    assert_eq!(pos, adts.len());
}

#[test]
fn aac_channel_configurations_agree_with_ffprobe() {
    // ffprobe: LC, 48000 Hz, 8 channels, 7.1
    let c = parse_audio_specific_config(&esds_config("aac-7.1.mp4")).unwrap();
    assert_eq!(
        (c.sample_rate, c.channel_configuration, c.channels),
        (48_000, 12, Some(8))
    );
    // ffprobe: LC, 48000 Hz, 3 channels, 2.1, from the program configuration that follows
    let c = parse_audio_specific_config(&esds_config("aac-2.1.mp4")).unwrap();
    assert_eq!((c.channel_configuration, c.channels), (0, Some(3)));
}

#[test]
fn apples_he_aac_he_aac_v2_and_eld_agree_with_ffprobe() {
    // ffprobe: HE-AAC, 48000 Hz, stereo
    let c = parse_audio_specific_config(&esds_config("aac-he-apple.mp4")).unwrap();
    assert_eq!(
        (c.object_type, c.sample_rate, c.channels),
        (2, 24_000, Some(2))
    );
    assert_eq!((c.sbr_sample_rate, c.ps), (Some(48_000), false));
    // ffprobe: HE-AACv2, 48000 Hz, stereo, from a mono core
    let c = parse_audio_specific_config(&esds_config("aac-hev2-apple.mp4")).unwrap();
    assert_eq!(
        (c.channels, c.sbr_sample_rate, c.ps),
        (Some(1), Some(48_000), true)
    );
    // ffprobe: ELD, 48000 Hz, stereo
    let c = parse_audio_specific_config(&esds_config("aac-eld-apple.mp4")).unwrap();
    assert_eq!(
        (c.object_type, c.sample_rate, c.channels),
        (39, 48_000, Some(2))
    );

    // Apple's HE-AAC ADTS frames describe the 24 kHz core, and chain to the file's end.
    let adts = read("aac-he-apple.aac");
    let mut pos = 0;
    while pos < adts.len() {
        let h = parse_adts(&adts[pos..]).unwrap();
        assert_eq!(
            (h.id, h.object_type, h.sample_rate, h.channels),
            (true, 2, 24_000, Some(2))
        );
        pos += h.frame_length;
    }
    assert_eq!(pos, adts.len());
}

#[test]
fn esds_also_wraps_dts() {
    // ffmpeg's MP4 muxer writes DTS as mp4a with an esds of object type 0xA9 and no setup data.
    let e = parse_esds(&mp4("dts-stereo.mp4", *b"esds").0).unwrap();
    assert_eq!(
        (e.object_type, e.stream_type, e.decoder_specific_info),
        (0xA9, 5, None)
    );
}

#[test]
fn truehd_frames_are_access_units_and_say_no_atmos() {
    // ffprobe: truehd, no Atmos in its profile, 48000 Hz, 6 channels. Each Matroska frame ffmpeg
    // writes is one access unit, and the first starts with a major sync.
    let data = read("truehd-5.1.mkv");
    let mkv = pieria_mkv::read(&data, &Limits::default()).unwrap();
    let track = mkv.tracks[0].number;
    let frames = pieria_mkv::first_frames(&data, &mkv, &[track], 1000, &Limits::default()).unwrap();
    assert!(frames.len() > 10);
    for f in &frames {
        let units: Vec<_> = truehd::access_units(&f.data).map(Result::unwrap).collect();
        assert_eq!(units.len(), 1, "one access unit, ending at the frame's end");
    }
    let sync = truehd::find_major_sync(&frames[0].data).unwrap().unwrap();
    assert_eq!(sync.atmos, Some(false));
}
