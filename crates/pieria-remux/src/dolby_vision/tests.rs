//! The profile 7 rewrite over the synthetic files `tests/files/make.sh` makes: profile 7 with a
//! residual that can be non-zero (Matroska) and one that is always zero (MP4), and profile 8.1.

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_headers::dolby_vision::rpu::{Prediction, Rpu};
use pieria_probe::{Details, Report};

use super::*;
use crate::{Fmp4, each_packet};

fn path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

fn tracks(report: &Report) -> Tracks {
    let Details::Video(v) = &report.streams[0].details else {
        panic!("the first stream is the video");
    };
    Tracks {
        video: report.streams[0].id,
        audio: None,
        reorder_frames: v.reorder_frames.unwrap(),
        frame_rate: v.frame_rate.unwrap(),
        audio_samples: None,
    }
}

fn streams(report: &Report, to_81: bool) -> Streams<'_> {
    Streams {
        video: &report.streams[0],
        audio: None,
        dolby_vision: true,
        dolby_vision_to_81: to_81,
    }
}

/// Every packet of the file, rewritten by `to_81` when given.
fn packets(name: &str, to_81: bool) -> (Vec<Packet>, Vec<u8>) {
    let source = std::fs::File::open(path(name)).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let (mkv, movie);
    let file = if name.ends_with(".mkv") {
        mkv = pieria_mkv::read(&source, &limits).unwrap();
        File::Matroska(&mkv)
    } else {
        movie = pieria_mp4::read(&source, &limits).unwrap();
        File::Mp4(&movie)
    };
    let tracks = tracks(&report);
    let streams = streams(&report, to_81);
    let mut rewrite = To81::new(&file, &tracks, &streams).unwrap();
    assert_eq!(rewrite.is_some(), to_81 && name.contains("-7-"), "{name}");
    let init = Fmp4::new(&source, &file, &tracks, &streams, 10_000_000_000, &limits)
        .unwrap()
        .init()
        .unwrap();
    let mut out = Vec::new();
    each_packet(&source, &file, &tracks, None, &limits, |mut p| {
        if let Some(r) = &mut rewrite {
            r.packet(&mut p)?;
        }
        out.push(p);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (out, init)
}

fn units(data: &[u8]) -> Vec<&[u8]> {
    pieria_headers::nal::length_prefixed(data, 4).unwrap()
}

fn kind(unit: &[u8]) -> u8 {
    (unit[0] >> 1) & 0x3F
}

#[test]
fn rewrites_every_frame_of_profile_7() {
    for (name, residual) in [
        ("dolby-vision-7-fel.mkv", true),
        ("dolby-vision-7-mel.mp4", false),
    ] {
        let (before, _) = packets(name, false);
        let (after, init) = packets(name, true);
        assert_eq!(before.len(), 12, "{name}");
        assert_eq!(after.len(), before.len(), "{name}");
        for (b, a) in before.iter().zip(&after) {
            assert_eq!(
                (a.pts, a.dts, a.duration, a.keyframe),
                (b.pts, b.dts, b.duration, b.keyframe)
            );
            let (b_units, a_units) = (units(&b.data), units(&a.data));
            assert_eq!(
                b_units.iter().filter(|u| kind(u) == 63).count(),
                1,
                "{name}"
            );
            assert!(
                a_units.iter().all(|u| kind(u) != 63),
                "{name}: the layer is dropped"
            );
            let picture = |us: &[&[u8]]| {
                us.iter()
                    .filter(|u| kind(u) < 32)
                    .map(|u| u.to_vec())
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                picture(&a_units),
                picture(&b_units),
                "{name}: the picture is kept"
            );
            let rpus: Vec<&&[u8]> = a_units.iter().filter(|u| kind(u) == 62).collect();
            assert_eq!(rpus.len(), 1);
            let rbsp = pieria_headers::nal::rbsp(&rpus[0][2..]);
            let rpu = Rpu::parse(&rbsp, None).unwrap();
            let seq = rpu.sequence.unwrap();
            assert!(seq.disable_residual && !seq.el_spatial_resampling_filter);
            let Prediction::Sent(frame) = &rpu.prediction else {
                panic!("each frame sends its prediction");
            };
            assert_eq!(frame.nlq, None);
            let identity = frame.pivots.iter().all(|p| p == &[0, 1023]);
            assert_eq!(
                identity, residual,
                "{name}: the mapping goes only with a residual"
            );
        }
        // The init segment holds a profile 8.1 record, in dvvC, for a dvh1 track.
        let at = init.windows(4).position(|w| w == b"dvvC").unwrap();
        let record = dolby_vision::parse_config(&init[at + 4..]).unwrap();
        assert_eq!(
            (record.profile, record.bl_signal_compatibility_id),
            (8, 1),
            "{name}"
        );
        assert!(record.rpu_present && !record.el_present && record.bl_present);
        assert!(init.windows(4).any(|w| w == b"dvh1"));
        assert!(!init.windows(4).any(|w| w == b"dvcC"));
    }
}

#[test]
fn leaves_other_profiles_as_they_are() {
    let (before, init_before) = packets("dolby-vision-81.mp4", false);
    let (after, init_after) = packets("dolby-vision-81.mp4", true);
    assert_eq!(before, after);
    assert_eq!(init_before, init_after);
}

fn matroska() -> (pieria_mkv::Matroska, Report) {
    let source = std::fs::File::open(path("dolby-vision-7-fel.mkv")).unwrap();
    let limits = Limits::default();
    (
        pieria_mkv::read(&source, &limits).unwrap(),
        pieria_probe::probe(&source, &limits).unwrap(),
    )
}

fn set_record(track: &mut pieria_mkv::Track, change: impl Fn(&mut DolbyVisionConfig)) {
    let addition = &mut track.block_additions[0];
    let mut c = dolby_vision::parse_config(&addition.extra_data).unwrap();
    change(&mut c);
    addition.extra_data = dolby_vision::write_config(&c).to_vec();
}

#[test]
fn refuses_profile_7_it_cannot_make_8_1() {
    let (mut mkv, report) = matroska();
    let (tracks, streams) = (tracks(&report), streams(&report, true));
    set_record(&mut mkv.tracks[0], |c| c.rpu_present = false);
    assert!(
        To81::new(&File::Matroska(&mkv), &tracks, &streams).is_err(),
        "no RPUs"
    );
    let (mut mkv, _) = matroska();
    set_record(&mut mkv.tracks[0], |c| c.bl_present = false);
    assert!(
        To81::new(&File::Matroska(&mkv), &tracks, &streams).is_err(),
        "the layer alone"
    );
    let (mut mkv, _) = matroska();
    let mut layer = mkv.tracks[0].clone();
    layer.number += 1;
    set_record(&mut layer, |c| c.bl_present = false);
    mkv.tracks.push(layer);
    assert!(
        To81::new(&File::Matroska(&mkv), &tracks, &streams).is_err(),
        "a layer track"
    );
    let (mkv, _) = matroska();
    let off = streams_off(&report);
    assert!(
        To81::new(&File::Matroska(&mkv), &tracks, &off)
            .unwrap()
            .is_none(),
        "not asked"
    );
}

fn streams_off(report: &Report) -> Streams<'_> {
    streams(report, false)
}

#[test]
fn refuses_a_frame_without_one_rpu() {
    let mut to_81 = To81 {
        length_size: 4,
        rpus: rpu::To81::new(),
        spare: Vec::new(),
    };
    let slice = [0, 0, 0, 3, 0x02, 0x01, 0xD0];
    let mut packet = Packet {
        role: Role::Video,
        pts: 0,
        dts: 0,
        duration: None,
        keyframe: true,
        data: slice.to_vec(),
    };
    assert!(to_81.packet(&mut packet).is_err());
    packet.role = Role::Audio;
    assert!(to_81.packet(&mut packet).is_ok());
    assert_eq!(packet.data, slice, "audio passes untouched");
    packet.role = Role::Video;
    packet.data = vec![0, 0, 0, 9, 0x02];
    assert!(
        to_81.packet(&mut packet).is_err(),
        "a length past the frame"
    );
}

#[test]
fn refuses_profile_7_from_a_transport_stream() {
    let (_, report) = matroska();
    let (tracks, on) = (tracks(&report), streams(&report, true));
    let ts = pieria_ts::TransportStream {
        packet_size: 188,
        prefix: 0,
        programs: Vec::new(),
    };
    let refused = To81::new(&File::Ts(&ts), &tracks, &on);
    assert!(matches!(refused, Err(Error::Unsupported { .. })));
    let kept = To81::new(&File::Ts(&ts), &tracks, &streams_off(&report));
    assert!(kept.unwrap().is_none(), "not asked for");
}
