//! A video track read as its elementary stream, over the files `tests/files/make.sh` makes and
//! the AV1 file `pieria-cli`'s tests use.

use pieria_core::Limits;
use pieria_probe::{DolbyVision, Report};

use super::*;

fn path(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    if let Some(name) = name.strip_prefix("probe:") {
        return dir.join("../pieria-probe/tests/files").join(name);
    }
    match name.strip_prefix("cli:") {
        Some(name) => dir.join("../pieria-cli/tests/files").join(name),
        None => dir.join("tests/files").join(name),
    }
}

/// The file's report, and what `each` makes of the file read.
fn with_file<T>(name: &str, each: impl FnOnce(&std::fs::File, &File<'_>, &Report) -> T) -> T {
    let source = std::fs::File::open(path(name)).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let (mkv, movie);
    let file = if name.ends_with(".mkv") || name.ends_with(".webm") {
        mkv = pieria_mkv::read(&source, &limits).unwrap();
        File::Matroska(&mkv)
    } else {
        movie = pieria_mp4::read(&source, &limits).unwrap();
        File::Mp4(&movie)
    };
    each(&source, &file, &report)
}

/// A frame's presentation time in nanoseconds, and its units.
type Frame = (i64, Vec<Vec<u8>>);

/// The track's elementary stream: its configuration units, then each frame.
fn read(name: &str) -> (Vec<Vec<u8>>, Vec<Frame>) {
    with_file(name, |source, file, report| {
        let stream = &report.streams[0];
        let elementary = Elementary::new(file, stream).unwrap();
        let (num, den) = elementary.tick();
        let mut frames = Vec::new();
        each_video_frame(source, file, stream.id, &Limits::default(), |f| {
            let ns = i64::try_from(
                i128::from(f.pts) * i128::from(num) * 1_000_000_000 / i128::from(den),
            );
            let units = elementary.units(&f.data)?;
            frames.push((ns.unwrap(), units.iter().map(|u| u.to_vec()).collect()));
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        (elementary.config().to_vec(), frames)
    })
}

fn hevc_type(unit: &[u8]) -> u8 {
    (unit[0] >> 1) & 0x3F
}

#[test]
fn reads_h264_as_its_parameter_sets_then_each_frames_units() {
    let (config, frames) = read("h264-bframes.mkv");
    let types: Vec<u8> = config.iter().map(|u| u[0] & 0x1F).collect();
    assert_eq!(
        types,
        [7, 8],
        "the record's sequence then picture parameter set"
    );
    // 4 s at 12 fps; every frame holds a slice, of an IDR picture first.
    assert_eq!(frames.len(), 48);
    assert_eq!(frames[0].1.last().map(|u| u[0] & 0x1F), Some(5));
    assert!(
        frames
            .iter()
            .all(|(_, units)| units.iter().any(|u| matches!(u[0] & 0x1F, 1 | 5)))
    );
    // The MP4 copy holds the same units, its times the same to the millisecond from the first
    // frame's (its own ticks are 1/16,000 s, Matroska's 1 ms).
    let (mp4_config, mp4_frames) = read("h264-bframes.mp4");
    assert_eq!(mp4_config, config);
    assert_eq!(mp4_frames.len(), frames.len());
    let start = |f: &[Frame]| f.iter().map(|(t, _)| *t).min().unwrap();
    let (a, b) = (start(&frames), start(&mp4_frames));
    for ((t, units), (mp4_t, mp4_units)) in frames.iter().zip(&mp4_frames) {
        assert_eq!(units, mp4_units);
        assert_eq!((t - a) / 1_000_000, (mp4_t - b + 500_000) / 1_000_000);
    }
    // B-frames are stored before the pictures they're shown after.
    assert!(frames.windows(2).any(|w| w[1].0 < w[0].0));
}

#[test]
fn reads_hevc_as_its_records_units_then_each_frames() {
    let (config, frames) = read("hevc-open-gop.mkv");
    let types: Vec<u8> = config.iter().map(|u| hevc_type(u)).collect();
    assert_eq!(
        &types[..3],
        [32, 33, 34],
        "video, sequence and picture parameter sets first"
    );
    assert_eq!(frames.len(), 48);
    assert!(
        frames
            .iter()
            .all(|(_, units)| units.iter().any(|u| hevc_type(u) < 32))
    );
    with_file("hevc-open-gop.mkv", |_, file, report| {
        let e = Elementary::new(file, &report.streams[0]).unwrap();
        assert!(e.is_hevc());
        assert_eq!(e.tick(), (1_000_000, 1_000_000_000));
    });
    with_file("dolby-vision-81.mp4", |_, file, report| {
        let e = Elementary::new(file, &report.streams[0]).unwrap();
        assert_eq!(e.tick(), (1, 12_288));
    });
}

#[test]
fn reads_av1_as_its_records_obus_then_each_temporal_unit() {
    let (config, frames) = read("cli:av1-access-256x144.webm");
    // The record's OBUs: a sequence header (type 1), with its size.
    assert_eq!(config.len(), 1);
    assert_eq!((config[0][0] >> 3) & 0x0F, 1);
    assert_eq!(frames.len(), 16);
    for (_, units) in &frames {
        assert_eq!(units.len(), 1, "a frame is one temporal unit");
    }
    let (mp4_config, mp4_frames) = read("cli:av1-access-256x144.mp4");
    assert_eq!(mp4_config, config);
    let units = |f: &[Frame]| f.iter().map(|(_, u)| u.clone()).collect::<Vec<_>>();
    assert_eq!(units(&mp4_frames), units(&frames));
    let times: Vec<i64> = frames.iter().map(|(t, _)| *t).collect();
    assert_eq!(times, (0..16).map(|i| i * 40_000_000).collect::<Vec<_>>());
}

#[test]
fn leaves_dolby_visions_rpus_and_enhancement_layer_out() {
    for name in [
        "dolby-vision-7-fel.mkv",
        "dolby-vision-7-mel.mp4",
        "dolby-vision-81.mp4",
    ] {
        let stored = with_file(name, |source, file, report| {
            let mut all = Vec::new();
            each_video_frame(
                source,
                file,
                report.streams[0].id,
                &Limits::default(),
                |f| {
                    all.extend(
                        nal::length_prefixed(&f.data, 4)?
                            .iter()
                            .map(|u| hevc_type(u)),
                    );
                    Ok(ControlFlow::Continue(()))
                },
            )
            .unwrap();
            all
        });
        assert!(stored.contains(&62), "{name} has RPUs");
        assert_eq!(stored.contains(&63), name.contains("-7-"), "{name}");
        let (config, frames) = read(name);
        let kept: Vec<u8> = config
            .iter()
            .chain(frames.iter().flat_map(|(_, u)| u))
            .map(|u| hevc_type(u))
            .collect();
        assert!(!kept.iter().any(|t| matches!(t, 62 | 63)), "{name}");
        let others = stored.iter().filter(|t| !matches!(t, 62 | 63)).count();
        assert_eq!(
            kept.len() - config.len(),
            others,
            "{name}: every other unit kept"
        );
    }
}

#[test]
fn refuses_dolby_vision_without_a_base_layer_to_show_alone() {
    with_file("dolby-vision-81.mp4", |_, file, report| {
        let with = |profile, compatibility| {
            let mut stream = report.streams[0].clone();
            let Details::Video(v) = &mut stream.details else {
                panic!("video");
            };
            v.dolby_vision = Some(DolbyVision {
                profile,
                level: 1,
                compatibility,
            });
            Elementary::new(file, &stream).map(|_| ())
        };
        assert!(matches!(with(5, 0), Err(Error::Unsupported { .. })));
        assert!(matches!(with(8, 0), Err(Error::Unsupported { .. })));
        for (profile, compatibility) in [(8, 1), (8, 2), (8, 4), (7, 6), (7, 0), (4, 2)] {
            assert_eq!(
                with(profile, compatibility),
                Ok(()),
                "{profile}.{compatibility}"
            );
        }
    });
}

#[test]
fn reads_vc1_advanced_as_its_setup_units_then_each_frames_bdus() {
    let (config, frames) = read("probe:vc1-advanced.mkv");
    let suffixes: Vec<u8> = config.iter().map(|u| u[0]).collect();
    assert_eq!(
        suffixes,
        [0x0F, 0x0E],
        "the sequence header, then the entry point"
    );
    // Each frame's BDUs after their start codes, the frame's last: the first frame and the
    // sixth after a sequence header or an entry point.
    let suffixes: Vec<Vec<u8>> = frames
        .iter()
        .map(|(_, units)| units.iter().map(|u| u[0]).collect())
        .collect();
    assert_eq!(suffixes.len(), 10);
    assert_eq!(suffixes[0], [0x0F, 0x0E, 0x0D]);
    assert_eq!(suffixes[5], [0x0E, 0x0D]);
    assert!(suffixes.iter().all(|s| s.last() == Some(&0x0D)));
}

#[test]
fn reads_vc1_main_as_a_sequence_layer_then_each_frame_whole() {
    let (config, frames) = read("probe:vc1-main.mkv");
    assert_eq!(config.len(), 1);
    let layer = pieria_headers::vc1::parse_sequence_layer(&config[0]).unwrap();
    assert_eq!(layer.struct_c.profile(), pieria_headers::vc1::Profile::Main);
    assert!(layer.width > 0 && layer.height > 0);
    assert!(frames.iter().all(|(_, units)| units.len() == 1));
}

#[test]
fn refuses_what_it_cannot_read_as_an_elementary_stream() {
    with_file("h264-bframes.mkv", |source, file, report| {
        // The audio stream.
        assert!(Elementary::new(file, &report.streams[1]).is_err());
        let e = Elementary::new(file, &report.streams[0]).unwrap();
        // A length past the frame's end, and a length of zero.
        assert!(e.units(&[0, 0, 0, 9, 0x65, 1]).is_err());
        assert!(e.units(&[0, 0, 0, 0]).is_err());
        assert_eq!(e.units(&[0, 0, 0, 2, 0x65, 1]).unwrap(), [[0x65, 1]]);
        // A copy without a configuration record.
        let File::Matroska(mkv) = file else {
            panic!("Matroska");
        };
        let mut bare = (*mkv).clone();
        bare.tracks[0].codec_private.clear();
        assert!(Elementary::new(&File::Matroska(&bare), &report.streams[0]).is_err());
        // Reading stops when asked, and gives the video track's frames alone.
        let mut seen = 0;
        each_video_frame(
            source,
            file,
            report.streams[0].id,
            &Limits::default(),
            |_| {
                seen += 1;
                Ok(if seen == 3 {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            },
        )
        .unwrap();
        assert_eq!(seen, 3);
        // A frame larger than the limits allow.
        let small = Limits {
            max_allocation: 16,
            ..Limits::default()
        };
        let read = each_video_frame(source, file, report.streams[0].id, &small, |_| {
            Ok(ControlFlow::Continue(()))
        });
        assert!(read.is_err());
    });
    let avi = std::fs::File::open(path("hevc-copy.avi")).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&avi, &limits).unwrap();
    let a = pieria_avi::read(&avi, &limits).unwrap();
    let index = pieria_avi::read_index(&avi, &a, &limits).unwrap();
    let file = File::Avi(&a, &index);
    assert!(Elementary::new(&file, &report.streams[0]).is_err());
    let each = each_video_frame(&avi, &file, 0, &limits, |_| Ok(ControlFlow::Continue(())));
    assert!(each.is_err());
}

#[test]
fn refuses_an_mp4_track_with_more_than_one_sample_description() {
    with_file("h264-bframes.mp4", |_, file, report| {
        let File::Mp4(movie) = file else {
            panic!("MP4");
        };
        assert!(Elementary::new(file, &report.streams[0]).is_ok());
        let mut two = (*movie).clone();
        let entry = two.tracks[0].entries[0].clone();
        two.tracks[0].entries.push(entry);
        let refused = Elementary::new(&File::Mp4(&two), &report.streams[0]);
        assert!(matches!(refused, Err(Error::Unsupported { .. })));
    });
}

#[test]
fn leaves_units_of_no_bytes_out_of_the_record() {
    with_file("h264-bframes.mkv", |_, file, report| {
        let File::Matroska(mkv) = file else {
            panic!("Matroska");
        };
        // The record's one sequence parameter set followed by a second of no bytes.
        let record = &mkv.tracks[0].codec_private;
        let sps_end = 8 + usize::from(u16::from_be_bytes([record[6], record[7]]));
        let mut patched = record[..5].to_vec();
        patched.push(0xE2);
        patched.extend(&record[6..sps_end]);
        patched.extend([0, 0]);
        patched.extend(&record[sps_end..]);
        assert_eq!(config::parse_avc_config(&patched).unwrap().sps.len(), 2);
        let mut copy = (*mkv).clone();
        copy.tracks[0].codec_private = patched;
        let e = Elementary::new(&File::Matroska(&copy), &report.streams[0]).unwrap();
        let types: Vec<u8> = e.config().iter().map(|u| u[0] & 0x1F).collect();
        assert_eq!(types, [7, 8]);
    });
}

#[test]
fn refuses_video_frames_laced_into_one_block() {
    let (track, frames) = with_file("h264-bframes.mkv", |source, file, report| {
        let File::Matroska(mkv) = file else {
            panic!("Matroska");
        };
        let mut frames = Vec::new();
        each_video_frame(
            source,
            file,
            report.streams[0].id,
            &Limits::default(),
            |f| {
                frames.push(f.data);
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
        (mkv.tracks[0].clone(), frames)
    });
    let write = |laced: bool| {
        let contents = pieria_mkv::Contents {
            timestamp_scale: 1_000_000,
            title: None,
            date_utc_ns: None,
            duration_ns: None,
            segment_uuid: None,
            prev_uuid: None,
            next_uuid: None,
            tracks: std::slice::from_ref(&track),
            chapters: &[],
            tags: &[],
        };
        let out = std::io::Cursor::new(Vec::new());
        let mut w = pieria_mkv::Writer::new(out, &contents, &Limits::default()).unwrap();
        for (i, data) in frames.iter().take(2).enumerate() {
            let lace = match laced {
                true => pieria_mkv::Lace {
                    index: i as u16,
                    count: 2,
                },
                false => pieria_mkv::Lace { index: 0, count: 1 },
            };
            let frame = pieria_mkv::Frame {
                track: track.number,
                timestamp: 0,
                keyframe: true,
                duration: None,
                lace,
                discard_padding: None,
                additions: Vec::new(),
                data: data.clone(),
            };
            w.frame(frame).unwrap();
        }
        w.finish().unwrap().into_inner()
    };
    let limits = Limits::default();
    for laced in [false, true] {
        let data = write(laced);
        let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
        let file = File::Matroska(&mkv);
        let read = each_video_frame(&data[..], &file, track.number, &limits, |_| {
            Ok(ControlFlow::Continue(()))
        });
        assert_eq!(read.is_err(), laced, "laced {laced}");
    }
}
