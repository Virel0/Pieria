//! Reads the AC-3, E-AC-3 and DTS streams and MP4 files `tests/files/make.sh` made with ffmpeg:
//! every frame's header against ffprobe, frame sizes chained to the file's end, and the `dac3`
//! and `dec3` boxes against the first frame they describe.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_headers::ac3::{SyncFrame, channel_count, parse_dac3, parse_syncframe};
use pieria_headers::dts::{DtsKind, describe};
use pieria_headers::eac3::{parse_dec3, program};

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
