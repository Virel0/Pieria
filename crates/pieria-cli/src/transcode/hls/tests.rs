use super::*;
use pieria_core::Limits;

#[test]
fn nanoseconds_become_ticks_rounded_to_the_nearest() {
    assert_eq!(ticks(41_708_333, 90_000), 3754);
    assert_eq!(ticks(-21_333_333, 48_000), -1024);
    assert_eq!(ticks(10_000_000_000, 48_000), 480_000);
    assert_eq!(ticks(5, 90_000), 0);
}

#[test]
fn the_audio_track_is_aac_counting_its_samples() {
    let audio = AudioSetup {
        config: [0x11, 0x90],
        sample_rate: 48_000,
        channels: 2,
        bit_rate: 192_000,
        described: None,
    };
    let track = audio_track(&audio).unwrap();
    assert_eq!((track.id, track.timescale), (2, 48_000));
    let SampleEntry::Audio {
        codec: AudioCodec::Mp4a { esds },
        channels,
        ..
    } = track.entry
    else {
        panic!("not mp4a");
    };
    assert_eq!(channels, 2);
    let parsed = pieria_headers::esds::parse_esds(&esds).unwrap();
    assert_eq!(parsed.decoder_specific_info, Some(vec![0x11, 0x90]));
}

#[test]
fn times_before_zero_dont_fit_a_fragment() {
    assert!(base(-1).is_err());
    assert_eq!(base(0).unwrap(), 0);
    assert!(duration(i64::from(u32::MAX) + 1).is_err());
    assert_eq!(duration(-5).unwrap(), 0);
}

#[test]
fn the_video_track_says_its_colour() {
    let video = VideoSetup {
        aspect: None,
        codec: VideoCodec::H265,
        size: [1920, 1080],
        colour: Some(([9, 16, 9], false)),
    };
    let track = video_track(video, vec![1, 2, 3]).unwrap();
    assert_eq!(track.extra.len(), 1);
    assert_eq!(&track.extra[0].kind, b"colr");
    // As ffmpeg writes limited BT.2020 PQ.
    assert_eq!(track.extra[0].body, b"nclx\x00\x09\x00\x10\x00\x09\x00");
    let unsaid = VideoSetup {
        aspect: None,
        colour: None,
        ..video
    };
    assert!(video_track(unsaid, vec![1]).unwrap().extra.is_empty());
}

#[test]
fn the_video_track_says_its_pixels_shape() {
    let video = VideoSetup {
        aspect: Some([64, 45]),
        codec: VideoCodec::H264,
        size: [600, 480],
        colour: Some(([1, 1, 1], false)),
    };
    let track = video_track(video, vec![1, 2, 3]).unwrap();
    let kinds: Vec<&[u8; 4]> = track.extra.iter().map(|e| &e.kind).collect();
    assert_eq!(kinds, [b"colr", b"pasp"]);
    assert_eq!(track.extra[1].body, [0, 0, 0, 64, 0, 0, 0, 45]);
}

#[test]
fn a_large_segment_is_written_in_pieces_and_leaves_nothing_where_one_fails() {
    use crate::transcode::units::{Sample, samples};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/h264-pyramid-176x144.h264");
    let mut sets = ParameterSets::default();
    samples(VideoCodec::H264, &std::fs::read(path).unwrap(), &mut sets).unwrap();
    let pictures: Vec<Picture> = (0..12i64)
        .map(|i| {
            let mut data = 300_001u32.to_be_bytes().to_vec();
            data.push(if i == 0 { 0x65 } else { 0x41 });
            data.resize(300_005, 0x80 + i as u8);
            Picture {
                ns: i * 40_000_000,
                sample: Sample {
                    data,
                    keyframe: i == 0,
                },
            }
        })
        .collect();
    let segment = Segment {
        number: 0,
        pictures: &pictures,
        end_ns: 480_000_000,
        audio: &[],
        ends: true,
    };
    let codec = TsCodec::H264 {
        record: sets.record(VideoCodec::H264).unwrap(),
    };
    let writer = || {
        let video = StreamSetup {
            pid: VIDEO_PID,
            codec: codec.clone(),
            language: None,
        };
        Writer::new(&[video]).unwrap()
    };
    let mut whole = Vec::new();
    let mut one = writer();
    one.start_chunk(&mut whole);
    for p in &pictures {
        let frame = pieria_ts::Frame {
            stream: 0,
            pts: p.ns * 9 / 100_000,
            dts: p.ns * 9 / 100_000,
            keyframe: p.sample.keyframe,
            data: &p.sample.data,
        };
        one.write_frame(&frame, &mut whole).unwrap();
    }
    one.end_chunk(&mut whole);
    let mut pieces: Vec<Vec<u8>> = Vec::new();
    let mut keep = |bytes: &[u8]| {
        pieces.push(bytes.to_vec());
        Ok(())
    };
    let times: Vec<i64> = pictures.iter().map(|p| p.ns).collect();
    let rest = ts(&mut writer(), (&segment, &times), (0, None), &mut keep).unwrap();
    pieces.push(rest);
    assert!(pieces.len() > 3);
    assert!(pieces.iter().all(|p| p.len() < PIECE + 400_000));
    assert!(pieces.concat() == whole, "the pieces make the segment");

    // The ninth picture's sample claims more bytes than it has: the first pieces are written,
    // then removed.
    let dir = std::env::temp_dir().join(format!("pieria-hls-pieces-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut broken = pictures.clone();
    broken[8].sample.data[..4].copy_from_slice(&[0xFF; 4]);
    let mut hls = Hls::new(&dir, (0, &[0]), false, 0).unwrap();
    let video = VideoSetup {
        aspect: None,
        codec: VideoCodec::H264,
        size: [176, 144],
        colour: None,
    };
    hls.set_streams(video, None);
    let broken = Segment {
        pictures: &broken,
        ..segment
    };
    assert!(hls.write(&broken, &sets).is_err());
    assert!(dir.join("seg0.ts.part").exists());
    drop(hls);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Segments in a new folder for small H.264 pictures, and the parameter sets they're coded with.
fn small(dir: &Path, fmp4: bool, offset_ns: i64) -> (Hls<'_>, ParameterSets) {
    small_from(dir, (0, &[0]), fmp4, offset_ns)
}

/// [`small`] for the segments from a number on, of those that start at the given times.
fn small_from<'a>(
    dir: &'a Path,
    segments: (usize, &[i64]),
    fmp4: bool,
    offset_ns: i64,
) -> (Hls<'a>, ParameterSets) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-pyramid-176x144.h264");
    let mut sets = ParameterSets::default();
    let stream = std::fs::read(path).unwrap();
    crate::transcode::units::samples(VideoCodec::H264, &stream, &mut sets).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    let mut hls = Hls::new(dir, segments, fmp4, offset_ns).unwrap();
    let video = VideoSetup {
        aspect: None,
        codec: VideoCodec::H264,
        size: [176, 144],
        colour: None,
    };
    hls.set_streams(video, None);
    (hls, sets)
}

/// Pictures of a few bytes shown at `seconds`, in the order coded.
fn at(seconds: &[i64]) -> Vec<Picture> {
    let one = |(i, &s): (usize, &i64)| Picture {
        ns: s * 1_000_000_000,
        sample: crate::transcode::units::Sample {
            data: vec![0, 0, 0, 2, if i == 0 { 0x65 } else { 0x41 }, 0x80],
            keyframe: i == 0,
        },
    };
    seconds.iter().enumerate().map(one).collect()
}

#[test]
fn no_clock_starts_before_zero_where_pictures_last_a_second() {
    let dir = std::env::temp_dir().join(format!("pieria-hls-slow-{}", std::process::id()));
    let pictures = at(&[0, 4, 2, 1, 3]);
    let segment = Segment {
        number: 0,
        pictures: &pictures,
        end_ns: 5_000_000_000,
        audio: &[],
        ends: true,
    };
    let (mut hls, sets) = small(&dir, false, 0);
    hls.set_delay(order::delay(2, 1_000_000_000));
    hls.write(&segment, &sets).unwrap();
    let bytes = std::fs::read(dir.join("seg0.ts")).unwrap();
    // A packet's adaptation field, where it has one, its flags, and the clock's upper 33 bits.
    let clocks: Vec<u64> = bytes
        .chunks(188)
        .filter(|p| p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x10 != 0)
        .map(|p| {
            u64::from(u32::from_be_bytes([p[6], p[7], p[8], p[9]])) << 1 | u64::from(p[10] >> 7)
        })
        .collect();
    assert_eq!(clocks[0], 90 * (1_400 - 700 - 500));
    assert!(clocks.windows(2).all(|w| w[0] < w[1]), "{clocks:?}");

    let (mut hls, sets) = small(&dir, true, 700_000_000);
    hls.set_delay(order::delay(2, 1_000_000_000));
    hls.write(&segment, &sets).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_key_picture_within_a_segment_is_written_to_a_fragment() {
    let dir = std::env::temp_dir().join(format!("pieria-hls-scene-{}", std::process::id()));
    let mut pictures = at(&[0, 1, 2]);
    // A scene starts at the last.
    pictures[2].sample.data[4] = 0x65;
    pictures[2].sample.keyframe = true;
    let segment = Segment {
        number: 0,
        pictures: &pictures,
        end_ns: 3_000_000_000,
        audio: &[],
        ends: true,
    };
    let (mut hls, sets) = small(&dir, true, 0);
    hls.write(&segment, &sets).unwrap();
    let whole = ["init.mp4", "seg0.m4s"].map(|n| std::fs::read(dir.join(n)).unwrap());
    let (whole, limits) = (whole.concat(), Limits::default());
    let movie = pieria_mp4::read(&whole, &limits).unwrap();
    let mut syncs = Vec::new();
    pieria_mp4::each_sample(&whole, &movie, &[1], None, &limits, |s| {
        syncs.push(s.sample.sync);
        Ok(std::ops::ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(syncs, [true, false, false]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_segment_that_cant_be_put_in_place_leaves_nothing() {
    let dir = std::env::temp_dir().join(format!("pieria-hls-place-{}", std::process::id()));
    let (mut hls, sets) = small(&dir, false, 0);
    // A folder stands where the segment is to go.
    std::fs::create_dir_all(dir.join("seg0.ts/taken")).unwrap();
    let segment = Segment {
        number: 0,
        pictures: &at(&[0]),
        end_ns: 40_000_000,
        audio: &[],
        ends: true,
    };
    assert!(hls.write(&segment, &sets).is_err());
    drop(hls);
    assert!(!dir.join("seg0.ts.part").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_last_segment_is_listed_once_wherever_the_run_starts() {
    let dir = std::env::temp_dir().join(format!("pieria-hls-last-{}", std::process::id()));
    let list = dir.join("segments.m3u8");
    let starts = [0, 1_000_000_000, 2_000_000_000];
    for from in 0..starts.len() {
        let (mut hls, sets) = small_from(&dir, (from, &starts), true, 0);
        for (number, start) in starts.iter().enumerate().skip(from) {
            assert!(number == from || list.exists());
            let _ = std::fs::remove_file(&list);
            let segment = Segment {
                number,
                pictures: &at(&[number as i64]),
                end_ns: start + 1_000_000_000,
                audio: &[],
                ends: true,
            };
            hls.write(&segment, &sets).unwrap();
        }
        // The last one waits for the list that ends it.
        assert!(!list.exists(), "from {from}");
        Box::new(hls).finish().unwrap();
        let text = std::fs::read_to_string(&list).unwrap();
        assert_eq!(text.matches("#EXTINF").count(), starts.len() - from);
        assert!(text.ends_with("#EXT-X-ENDLIST\n"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
