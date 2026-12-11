use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::nal::annex_b;

use super::assembly::{check_slice, format, starts_picture};
use super::*;

/// The H.264 streams `pieria-headers` tests its decoded picture buffer on, made by ffmpeg's
/// libx264 as a black box (that crate's `tests/files/h264/make.sh`).
fn stream_file(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/h264")
        .join(name);
    std::fs::read(path).unwrap()
}

/// The steps a stream gives, or why it was refused, and its stats.
fn steps(name: &str) -> (Result<Vec<Step>, DecodeError>, Stats) {
    let data = stream_file(&format!("{name}.h264"));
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

/// The pictures put out, as their indices in decoding order, checking each step on the way.
fn output_order(name: &str, steps: &[Step]) -> Vec<usize> {
    let data = stream_file(&format!("{name}.h264"));
    let slices: Vec<&[u8]> = annex_b(&data)
        .into_iter()
        .filter(|n| matches!(n[0] & 0x1F, 1 | 5))
        .collect();
    let mut next_slice = 0;
    let mut owner = [usize::MAX; 17];
    let mut decoded = 0;
    let mut order = Vec::new();
    for step in steps {
        match step {
            Step::Decode(job) => {
                check_job(job);
                // Every slice is there, in order, after its start code.
                for (k, &at) in job.slice_offsets.iter().enumerate() {
                    let end = job
                        .slice_offsets
                        .get(k + 1)
                        .map_or(job.bitstream.len(), |&e| e as usize);
                    let at = at as usize;
                    assert_eq!(&job.bitstream[at..at + 3], &[0, 0, 1]);
                    assert_eq!(&job.bitstream[at + 3..end], slices[next_slice], "{name}");
                    next_slice += 1;
                }
                owner[usize::from(job.slot)] = decoded;
                decoded += 1;
            }
            Step::Output { slot, .. } => order.push(owner[usize::from(*slot)]),
            Step::Conceal { from, to } => {
                assert!(from != to && *from < 17 && *to < 17, "{name}");
                assert!(owner[usize::from(*from)] != usize::MAX, "{name}");
            }
        }
    }
    assert_eq!(next_slice, slices.len(), "{name}: slices");
    order
}

/// What every job must hold before it reaches a driver.
fn check_job(job: &Job) {
    let f = job.format;
    assert!(f.slots >= 2 && f.slots <= 17);
    assert!(job.slot < f.slots);
    assert!(job.references.len() <= usize::from(f.references));
    for (i, r) in job.references.iter().enumerate() {
        assert!(r.slot < f.slots && r.slot != job.slot);
        assert!(job.references[..i].iter().all(|o| o.slot != r.slot));
    }
    assert_eq!(job.picture.sps_id, job.sps.seq_parameter_set_id);
    assert_eq!(job.picture.pps_id, job.pps.pic_parameter_set_id);
    assert!(job.slice_offsets.windows(2).all(|w| w[0] < w[1]));
    if job.picture.idr {
        assert!(job.references.is_empty() && job.picture.intra);
    }
}

fn expected_order(name: &str) -> Vec<usize> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/h264")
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
        "baseline",
        "main",
        "high",
        "defaults-a",
        "defaults-b",
        "mbaff",
        "pyramid",
        "open-gop",
        "refs",
        "interlaced",
        "gaps",
    ];
    for name in names {
        let (steps, stats) = steps(name);
        let steps = steps.unwrap_or_else(|e| panic!("{name}: {e}"));
        let order = output_order(name, &steps);
        assert_eq!(order, expected_order(name), "{name}");
        assert_eq!(stats.pictures as usize, order.len(), "{name}");
        assert_eq!(stats.skipped_slices + stats.dropped_pictures, 0, "{name}");
        // Only the stream with pictures dropped refers to pictures that aren't there, and has
        // its three frames inferred for the gap filled.
        assert_eq!(stats.missing_references > 0, name == "gaps", "{name}");
        let conceal = steps
            .iter()
            .filter(|s| matches!(s, Step::Conceal { .. }))
            .count();
        assert_eq!(conceal, if name == "gaps" { 3 } else { 0 }, "{name}");
    }
}

#[test]
fn gathers_a_pictures_slices() {
    let (steps, _) = steps("baseline");
    let jobs: Vec<Box<Job>> = steps
        .unwrap()
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(job),
            Step::Output { .. } | Step::Conceal { .. } => None,
        })
        .collect();
    assert_eq!(jobs.len(), 3);
    assert!(jobs.iter().all(|j| j.slice_offsets.len() == 2));
    let format = jobs[0].format;
    assert_eq!(format.coded_extent, [64, 48]);
    assert_eq!(format.crop, [0, 0, 60, 44]);
    assert!(!format.interlaced);
}

#[test]
fn describes_references() {
    let (steps, _) = steps("refs");
    let last = steps
        .unwrap()
        .into_iter()
        .rev()
        .find_map(|s| match s {
            Step::Decode(job) => Some(job),
            Step::Output { .. } | Step::Conceal { .. } => None,
        })
        .unwrap();
    // Twelve P pictures with five references: the last refers to the five before it.
    assert_eq!(last.references.len(), 5);
    let mut frames: Vec<u16> = last.references.iter().map(|r| r.info.frame_num).collect();
    frames.sort_unstable();
    assert_eq!(frames, [6, 7, 8, 9, 10]);
    assert!(last.references.iter().all(|r| !r.info.long_term));
    assert_eq!(last.picture.frame_num, 11);
    assert!(!last.picture.intra && last.picture.reference);
}

#[test]
fn refuses_what_the_gpu_path_doesnt_decode() {
    let (refused, _) = steps("high444");
    let Err(DecodeError::Unsupported(why)) = refused else {
        panic!("{refused:?}")
    };
    assert!(why.contains("profile 244"), "{why}");
    let (steps, _) = steps("interlaced");
    let job = steps
        .unwrap()
        .into_iter()
        .find_map(|s| match s {
            Step::Decode(job) => Some(job),
            Step::Output { .. } | Step::Conceal { .. } => None,
        })
        .unwrap();
    assert!(job.format.interlaced);
    let data = stream_file("interlaced.h264");
    let mut field = None;
    let mut stream = Stream::new(&Limits::default());
    for nal in annex_b(&data) {
        if nal[0] & 0x1F == 5 {
            let (sps, pps) = stream.sets_for(nal).unwrap();
            let limits = Limits::default();
            let mut slice =
                pieria_headers::h264::parse_slice_header(nal, &sps, &pps, &limits).unwrap();
            slice.field_pic = true;
            field = Some(slice);
            break;
        }
        stream.push(nal, &mut Vec::new()).unwrap();
    }
    let Err(DecodeError::Unsupported(why)) = check_slice(&field.unwrap()) else {
        panic!("a field picture taken")
    };
    assert!(why.contains("field pictures"), "{why}");
    let sps = annex_b(&stream_file("high.h264"))
        .into_iter()
        .find(|n| n[0] & 0x1F == 7)
        .map(|n| pieria_headers::h264::parse_sequence(n, &Limits::default()).unwrap())
        .unwrap();
    assert!(format(&sps).is_ok());
    for change in [
        |s: &mut Sps| s.chroma_format_idc = 2,
        |s: &mut Sps| s.bit_depth_luma_minus8 = 2,
    ] {
        let mut other = sps.clone();
        change(&mut other);
        let Err(DecodeError::Unsupported(why)) = format(&other) else {
            panic!("{other:?}")
        };
        assert!(why.contains("4:2:0 at 8 bits"), "{why}");
    }
}

#[test]
fn tells_pictures_apart() {
    let data = stream_file("baseline.h264");
    let mut stream = Stream::new(&Limits::default());
    let mut headers = Vec::new();
    for nal in annex_b(&data) {
        if matches!(nal[0] & 0x1F, 1 | 5) {
            let (sps, pps) = stream.sets_for(nal).unwrap();
            let limits = Limits::default();
            headers
                .push(pieria_headers::h264::parse_slice_header(nal, &sps, &pps, &limits).unwrap());
        } else {
            stream.push(nal, &mut Vec::new()).unwrap();
        }
    }
    // Two slices a picture: the second continues the first, the third starts the next.
    assert!(!starts_picture(&headers[0], &headers[1], 2));
    assert!(starts_picture(&headers[1], &headers[2], 2));
    let mut other = headers[1].clone();
    other.nal_ref_idc = 0;
    assert!(starts_picture(&headers[0], &other, 2));
    other = headers[1].clone();
    other.idr_pic_id += 1;
    assert!(starts_picture(&headers[0], &other, 2));
}

#[test]
fn a_delimiter_starts_a_picture_whose_header_repeats_the_last() {
    // All-intra encoders may give every IDR picture the same idr_pic_id; an access unit
    // delimiter before each still starts a new picture.
    let data = stream_file("baseline.h264");
    let units = annex_b(&data);
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for nal in units.iter().filter(|n| matches!(n[0] & 0x1F, 7 | 8)) {
        stream.push(nal, &mut steps).unwrap();
    }
    let idr: Vec<&[u8]> = units.iter().copied().filter(|n| n[0] & 0x1F == 5).collect();
    assert_eq!(idr.len(), 2, "baseline's IDR picture has two slices");
    for _ in 0..3 {
        stream.push(&[0x09, 0xF0], &mut steps).unwrap();
        for nal in &idr {
            stream.push(nal, &mut steps).unwrap();
        }
    }
    stream.finish(&mut steps);
    let decodes = steps
        .iter()
        .filter(|s| matches!(s, Step::Decode(_)))
        .count();
    assert_eq!(decodes, 3);
    assert_eq!(stream.stats().skipped_slices, 0);
}

#[test]
fn skips_what_it_cant_read() {
    let data = stream_file("main.h264");
    let units = annex_b(&data);
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    // Slices before their parameter sets, then a cut slice.
    for nal in units.iter().filter(|n| n[0] & 0x1F == 5) {
        stream.push(nal, &mut steps).unwrap();
    }
    assert_eq!(stream.stats().skipped_slices, 1);
    for nal in &units {
        if matches!(nal[0] & 0x1F, 7 | 8) {
            stream.push(nal, &mut steps).unwrap();
        }
    }
    let idr = units.iter().find(|n| n[0] & 0x1F == 5).unwrap();
    stream.push(&idr[..4], &mut steps).unwrap();
    assert_eq!(stream.stats().skipped_slices, 2);
    assert!(steps.is_empty());
}

#[test]
fn keeps_a_pictures_slices_within_the_largest_allocation() {
    // Two slices a picture; room for one slice's header and lists, not two.
    let data = stream_file("baseline.h264");
    let limits = Limits {
        max_allocation: 300,
        ..Limits::default()
    };
    let mut stream = Stream::new(&limits);
    let mut steps = Vec::new();
    for nal in annex_b(&data) {
        stream.push(nal, &mut steps).unwrap();
    }
    stream.finish(&mut steps);
    let jobs: Vec<&Job> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(&**job),
            _ => None,
        })
        .collect();
    assert!(!jobs.is_empty());
    for job in jobs {
        assert_eq!(job.slices.len(), 1);
        let held: u64 = job.slices.iter().map(Slice::footprint).sum();
        assert!(held <= limits.max_allocation);
    }
    assert!(stream.stats().skipped_slices > 0);
}
