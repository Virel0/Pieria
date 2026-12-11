use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::hevc::{SpsRangeExtension, parse_sequence};
use pieria_headers::nal::annex_b;

use super::assembly::format;
use super::*;
use crate::decode::{Codec, DecodeError, Stats};

/// The H.265 streams `pieria-headers` tests its decoded picture buffer on, made by ffmpeg's
/// libx265 as a black box (that crate's `tests/files/hevc/make.sh`).
fn stream_file(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/hevc")
        .join(name);
    std::fs::read(path).unwrap()
}

/// The steps a stream gives, or why it was refused, and its stats.
fn steps(name: &str) -> (Result<Vec<HevcStep>, DecodeError>, Stats) {
    let data = stream_file(&format!("{name}.h265"));
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for nal in annex_b(&data) {
        if let Err(e) = stream.push(nal, &mut steps) {
            return (Err(e), stream.stats());
        }
    }
    stream.finish(&mut steps);
    (Ok(steps), stream.stats())
}

fn nal_type(nal: &[u8]) -> u8 {
    (nal[0] >> 1) & 0x3F
}

/// The pictures put out, as the indices of their access units in decoding order, checking each
/// step on the way: every job holds whole segments of one picture, in order.
fn output_order(name: &str, steps: &[HevcStep]) -> Vec<usize> {
    let data = stream_file(&format!("{name}.h265"));
    let units = annex_b(&data);
    let firsts: Vec<&[u8]> = units
        .iter()
        .copied()
        .filter(|n| nal_type(n) < 32 && n[2] & 0x80 != 0)
        .collect();
    let mut next_unit = 0;
    let mut owner = [usize::MAX; 17];
    let mut order = Vec::new();
    for step in steps {
        match step {
            Step::Decode(job) => {
                check_job(job);
                let first = &job.bitstream[3..job
                    .slice_offsets
                    .get(1)
                    .map_or(job.bitstream.len(), |&e| e as usize)];
                let unit = next_unit
                    + firsts[next_unit..]
                        .iter()
                        .position(|f| *f == first)
                        .unwrap_or_else(|| panic!("{name}: a job's first segment"));
                owner[usize::from(job.slot)] = unit;
                next_unit = unit + 1;
                for (k, &at) in job.slice_offsets.iter().enumerate() {
                    let at = at as usize;
                    assert_eq!(&job.bitstream[at..at + 3], &[0, 0, 1], "{name}");
                    let end = job
                        .slice_offsets
                        .get(k + 1)
                        .map_or(job.bitstream.len(), |&e| e as usize);
                    let segment = &job.bitstream[at + 3..end];
                    assert!(units.contains(&segment), "{name}: a segment cut");
                    assert_eq!(nal_type(segment), nal_type(first), "{name}");
                }
            }
            Step::Output { slot, .. } => order.push(owner[usize::from(*slot)]),
            Step::Conceal { .. } => panic!("{name}: H.265 has nothing to conceal"),
        }
    }
    order
}

/// What every job must hold before it reaches a driver.
fn check_job(job: &Job) {
    let f = job.format;
    assert_eq!(f.codec, Codec::H265);
    assert!(f.slots >= 2 && f.slots <= 17);
    assert!(job.slot < f.slots);
    assert!(job.references.len() <= usize::from(f.references));
    for (i, r) in job.references.iter().enumerate() {
        assert!(r.slot < f.slots && r.slot != job.slot);
        assert!(job.references[..i].iter().all(|o| o.slot != r.slot));
    }
    let p = &job.picture;
    let lists = [&p.st_curr_before, &p.st_curr_after, &p.lt_curr];
    assert!(lists.iter().map(|l| l.len()).sum::<usize>() <= MOST_CURRENT);
    for slot in lists.into_iter().flatten() {
        assert!(job.references.iter().any(|r| r.slot == *slot));
    }
    assert_eq!(p.sps_id, job.sps.sps_seq_parameter_set_id);
    assert_eq!(p.pps_id, job.pps.pps_pic_parameter_set_id);
    assert_eq!(p.vps_id, job.vps.vps_video_parameter_set_id);
    assert!(job.slice_offsets.windows(2).all(|w| w[0] < w[1]));
    if p.irap {
        assert!(p.st_curr_before.is_empty() && p.st_curr_after.is_empty());
    }
}

fn expected_order(name: &str) -> Vec<usize> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/hevc")
        .join(format!("{name}.order"));
    std::fs::read_to_string(path)
        .unwrap()
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect()
}

#[test]
fn puts_pictures_out_in_ffmpegs_order() {
    let names = [
        "open-gop",
        "slices",
        "main10",
        "sublayers",
        "sps-sets",
        "scaling",
        "pyramid",
        "cut",
        "mid",
        "eos",
    ];
    for name in names {
        let (steps, stats) = steps(name);
        let steps = steps.unwrap_or_else(|e| panic!("{name}: {e}"));
        let order = output_order(name, &steps);
        assert_eq!(order, expected_order(name), "{name}");
        // The CRA picture after eos's end of sequence drops the two pictures still waiting,
        // unseen, as C.5.2.2 says.
        let unseen = if name == "eos" { 2 } else { 0 };
        assert_eq!(stats.pictures as usize, order.len() + unseen, "{name}");
        assert_eq!(stats.skipped_slices + stats.dropped_pictures, 0, "{name}");
        assert_eq!(stats.missing_references, 0, "{name}");
        // Streams that start at a CRA picture, or before one, leave out its RASL pictures and
        // what comes before it; so does the CRA picture after an end of sequence.
        let skipped = match name {
            "cut" | "eos" => 3,
            "mid" => 6,
            _ => 0,
        };
        assert_eq!(stats.skipped_pictures, skipped, "{name}");
    }
}

#[test]
fn gathers_a_pictures_segments() {
    let (steps, _) = steps("slices");
    let jobs: Vec<Box<Job>> = steps
        .unwrap()
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(job),
            Step::Output { .. } | Step::Conceal { .. } => None,
        })
        .collect();
    assert_eq!(jobs.len(), 6);
    assert!(jobs.iter().all(|j| j.slice_offsets.len() == 3));
    let format = jobs[0].format;
    assert_eq!(format.coded_extent, [64, 64]);
    assert_eq!(format.crop, [0, 0, 64, 64]);
    assert_eq!((format.profile_idc, format.bit_depth), (1, 8));
}

#[test]
fn describes_reference_picture_sets() {
    let (steps, _) = steps("pyramid");
    let jobs: Vec<Box<Job>> = steps
        .unwrap()
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(job),
            Step::Output { .. } | Step::Conceal { .. } => None,
        })
        .collect();
    let idr = &jobs[0].picture;
    assert!(idr.irap && idr.idr && idr.poc == 0);
    assert!(jobs[0].references.is_empty());
    // The second picture is the P picture eight on, referring to the IDR picture before it.
    let p = &jobs[1];
    assert_eq!(p.picture.poc, 8);
    assert_eq!(p.picture.st_curr_before, [jobs[0].slot]);
    assert!(p.picture.st_curr_after.is_empty() && p.picture.lt_curr.is_empty());
    assert_eq!(p.references.len(), 1);
    assert_eq!((p.references[0].poc, p.references[0].long_term), (0, false));
    // The B picture between them refers to both, one each side.
    let b = &jobs[2];
    assert_eq!(b.picture.poc, 4);
    assert_eq!(b.picture.st_curr_before, [jobs[0].slot]);
    assert_eq!(b.picture.st_curr_after, [jobs[1].slot]);
}

#[test]
fn takes_main_10_as_p010() {
    let (steps, _) = steps("main10");
    let job = steps
        .unwrap()
        .into_iter()
        .find_map(|s| match s {
            Step::Decode(job) => Some(job),
            Step::Output { .. } | Step::Conceal { .. } => None,
        })
        .unwrap();
    assert_eq!((job.format.profile_idc, job.format.bit_depth), (2, 10));
}

#[test]
fn refuses_what_the_gpu_path_doesnt_decode() {
    let sps = annex_b(&stream_file("open-gop.h265"))
        .into_iter()
        .find(|n| nal_type(n) == 33)
        .map(|n| parse_sequence(n, &Limits::default()).unwrap())
        .unwrap();
    assert!(format(&sps).is_ok());
    let refused = |change: fn(&mut pieria_headers::hevc::Sps), what: &str| {
        let mut other = sps.clone();
        change(&mut other);
        let Err(DecodeError::Unsupported(why)) = format(&other) else {
            panic!("{other:?}")
        };
        assert!(why.contains(what), "{why}");
    };
    refused(|s| s.chroma_format_idc = 2, "4:2:0");
    refused(|s| s.chroma_format_idc = 0, "4:2:0");
    refused(|s| s.bit_depth_luma_minus8 = 4, "8 or 10 bits");
    refused(|s| s.bit_depth_chroma_minus8 = 2, "8 or 10 bits");
    refused(
        |s| {
            s.profile_tier_level.general.profile_idc = 4;
            s.profile_tier_level.general.compatibility_flags = 1 << 27;
        },
        "profile 4",
    );
    refused(
        |s| {
            s.range_extension = Some(SpsRangeExtension {
                implicit_rdpcm_enabled: true,
                ..Default::default()
            });
        },
        "range extension",
    );
    // A range extension profile's stream that says it conforms to Main is decoded as Main.
    let mut main = sps.clone();
    main.profile_tier_level.general.profile_idc = 4;
    main.profile_tier_level.general.compatibility_flags = 1 << 30;
    assert_eq!(format(&main).unwrap().profile_idc, 1);
}

#[test]
fn skips_what_it_cant_read() {
    let data = stream_file("open-gop.h265");
    let units = annex_b(&data);
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    // Segments before their parameter sets, then a cut segment.
    let slices: Vec<&[u8]> = units.iter().copied().filter(|n| nal_type(n) < 32).collect();
    stream.push(slices[0], &mut steps).unwrap();
    assert_eq!(stream.stats().skipped_slices, 1);
    for nal in units.iter().filter(|n| (32..=34).contains(&nal_type(n))) {
        stream.push(nal, &mut steps).unwrap();
    }
    stream.push(&slices[0][..4], &mut steps).unwrap();
    assert_eq!(stream.stats().skipped_slices, 2);
    // A segment of another layer is no concern of the base layer's decoder.
    let mut other = slices[0].to_vec();
    other[1] |= 0x08;
    stream.push(&other, &mut steps).unwrap();
    assert_eq!(stream.stats().skipped_slices, 2);
    assert!(steps.is_empty());
}

#[test]
fn stands_in_for_pictures_that_arent_there() {
    // open-gop without its second picture in decoding order (a P picture the next refer to).
    let data = stream_file("open-gop.h265");
    let units = annex_b(&data);
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    let mut pictures = 0;
    for nal in &units {
        if nal_type(nal) < 32 && nal[2] & 0x80 != 0 {
            pictures += 1;
        }
        if pictures != 2 || nal_type(nal) >= 32 {
            stream.push(nal, &mut steps).unwrap();
        }
    }
    stream.finish(&mut steps);
    assert!(stream.stats().missing_references > 0);
    for step in &steps {
        if let Step::Decode(job) = step {
            check_job(job);
        }
    }
}

#[test]
fn leaves_out_dependent_segments_after_one_it_left_out() {
    // `slices` with dependent slice segments turned on in its picture parameter set: after
    // pps_pic_parameter_set_id and pps_seq_parameter_set_id, both ue(0) ('1'), comes
    // dependent_slice_segments_enabled_flag.
    let data = stream_file("slices.h265");
    let units = annex_b(&data);
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for nal in units.iter().filter(|n| (32..=34).contains(&nal_type(n))) {
        let mut nal = nal.to_vec();
        if nal_type(&nal) == 34 {
            assert_eq!(nal[2] & 0xC0, 0xC0);
            nal[2] |= 0x20;
        }
        stream.push(&nal, &mut steps).unwrap();
    }
    let firsts: Vec<&[u8]> = units
        .iter()
        .copied()
        .filter(|n| nal_type(n) < 32 && n[2] & 0x80 != 0)
        .collect();
    let (idr, picture, next) = (firsts[0], firsts[1], firsts[2]);
    assert!(nal_type(picture) < 16, "a picture that isn't IRAP");
    // A segment of `picture` from its payload's bits: it shares the picture's NAL header.
    let segment = |payload: &[u8]| [&picture[..2], payload, &[0xAA, 0xAA]].concat();
    // Dependent segments at blocks 1 and 9 of 16: first_slice_segment_in_pic_flag 0, PPS ue(0),
    // dependent_slice_segment_flag 1, a 4-bit address, no entry points (ue(0)), alignment.
    let (d1, d9) = (segment(&[0x63, 0x80]), segment(&[0x73, 0x80]));
    // An independent segment whose header can't be read: it names PPS 5.
    let broken = segment(&[0x1A]);
    stream.push(idr, &mut steps).unwrap();
    stream.push(picture, &mut steps).unwrap();
    for nal in [&d1, &broken, &d9] {
        stream.push(nal, &mut steps).unwrap();
    }
    stream.push(next, &mut steps).unwrap();
    let jobs: Vec<&Job> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(&**job),
            Step::Output { .. } | Step::Conceal { .. } => None,
        })
        .collect();
    // The picture's first segment and the dependent one after it; the one after the broken
    // segment continues a header that isn't there.
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[1].slice_offsets.len(), 2);
    assert_eq!(stream.stats().skipped_slices, 2);
}

/// Each picture's tag comes back once: in its output, or among those the stream won't put out,
/// which are the pictures skipped (RASL pictures and those before a stream's first IRAP
/// picture) and those a sequence start drops unseen.
#[cfg(feature = "dolby-vision-5")]
#[test]
fn reports_each_pictures_tag_once_shown_or_not() {
    for (name, unshown) in [
        ("cut", 3),
        ("mid", 6),
        ("eos", 5),
        ("pyramid", 0),
        ("open-gop", 0),
    ] {
        let data = stream_file(&format!("{name}.h265"));
        let mut stream = Stream::new(&Limits::default());
        stream.report_unshown(true);
        let mut steps = Vec::new();
        let mut gone = Vec::new();
        let mut units = 0u64;
        for nal in annex_b(&data) {
            if nal_type(nal) < 32 && nal[2] & 0x80 != 0 {
                units += 1;
                stream.set_tag(Some(units));
            }
            stream.push(nal, &mut steps).unwrap();
            gone.extend(stream.take_unshown());
        }
        stream.finish(&mut steps);
        gone.extend(stream.take_unshown());
        let shown: Vec<Option<u64>> = steps
            .iter()
            .filter_map(|s| match s {
                Step::Output { tag, .. } => Some(*tag),
                _ => None,
            })
            .collect();
        assert_eq!(gone.len(), unshown, "{name}: {gone:?}");
        let mut every: Vec<Option<u64>> = shown.into_iter().chain(gone).collect();
        every.sort_unstable();
        let all: Vec<Option<u64>> = (1..=units).map(Some).collect();
        assert_eq!(every, all, "{name}");
    }
}

/// A stream nobody asks for unshown pictures keeps none of their tags, however many it skips.
#[cfg(feature = "dolby-vision-5")]
#[test]
fn keeps_no_unshown_tags_unless_asked() {
    let data = stream_file("mid.h265");
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for (tag, nal) in (1u64..).zip(annex_b(&data)) {
        stream.set_tag(Some(tag));
        stream.push(nal, &mut steps).unwrap();
    }
    stream.finish(&mut steps);
    assert!(stream.stats().skipped_pictures > 0);
    assert!(stream.take_unshown().is_empty());
}
