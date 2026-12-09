use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::av1::temporal_units;

use super::*;
use crate::decode::{Codec, DecodeError, Step};

/// An AV1 stream of `pieria-headers`' tests (its `tests/files/av1/make.sh` made them with
/// SVT-AV1).
fn stream(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/av1")
        .join(format!("{name}.obu"));
    std::fs::read(path).unwrap()
}

/// The steps of a whole stream, or the refusal that stopped it.
fn steps(data: &[u8]) -> Result<(Vec<Av1Step>, Stream), DecodeError> {
    let limits = Limits::default();
    let mut stream = Stream::new(&limits);
    let mut steps = Vec::new();
    for unit in temporal_units(data, &limits).unwrap() {
        stream.push(unit, &mut steps)?;
    }
    Ok((steps, stream))
}

/// The number of frames ffprobe puts out of a stream (its `.frames` file).
fn frames_shown(name: &str) -> usize {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/av1")
        .join(format!("{name}.frames"));
    std::fs::read_to_string(path).unwrap().lines().count()
}

/// Checks every job as a driver needs it: slots below the count, references distinct and
/// none in the frame's own slot, each name among them, tiles inside the bitstream, which starts
/// with a frame header OBU or frame OBU; and each output of a slot decoded into before.
fn check(steps: &[Av1Step]) {
    let mut decoded = [false; SLOTS as usize];
    for step in steps {
        match step {
            Step::Decode(job) => {
                assert!(job.slot < SLOTS);
                assert_eq!(job.format.codec, Codec::Av1);
                assert!(job.references.len() <= usize::from(REFERENCES));
                for (i, r) in job.references.iter().enumerate() {
                    assert!(r.slot < SLOTS && r.slot != job.slot);
                    assert!(job.references[..i].iter().all(|o| o.slot != r.slot));
                }
                for name in job.names.iter().flatten() {
                    assert!(job.references.iter().any(|r| r.slot == *name));
                }
                assert_eq!(job.names.is_none(), job.header.is_intra());
                let kind = (job.bitstream[0] >> 3) & 0xF;
                assert!(kind == 3 || kind == 6, "OBU type {kind}");
                assert_eq!(
                    job.tiles.len() as u32,
                    job.header.tile_info.num_tiles(),
                    "tiles"
                );
                for t in &job.tiles {
                    assert!(t.offset > 0 && t.size > 0);
                    assert!((t.offset + t.size) as usize <= job.bitstream.len());
                }
                let [_, _, w, h] = job.format.crop;
                assert_eq!(job.setup.size, [w, h]);
                decoded[usize::from(job.slot)] = true;
            }
            Step::Output { slot, .. } => assert!(decoded[usize::from(*slot)]),
            Step::Conceal { .. } => panic!("AV1 has nothing to conceal"),
        }
    }
}

/// Every stream of the header tests: each frame shown is put out once, in order, and each
/// frame decoded names what a driver needs.
#[test]
fn turns_streams_into_jobs() {
    for name in [
        "access",
        "cut",
        "intra",
        "switch",
        "grain",
        "superres",
        "segments",
        "tiles",
        "restoration",
        "motion",
        "still",
    ] {
        let (steps, stream) = steps(&stream(name)).unwrap();
        check(&steps);
        let orders: Vec<i32> = steps
            .iter()
            .filter_map(|s| match s {
                Step::Output { order, .. } => Some(*order),
                _ => None,
            })
            .collect();
        assert_eq!(orders.len(), frames_shown(name), "{name}");
        assert!(orders.iter().zip(0..).all(|(o, i)| *o == i), "{name}");
        let stats = stream.stats();
        assert_eq!(stats.dropped_pictures, 0, "{name}");
        assert_eq!(stats.skipped_pictures, 0, "{name}");
        let decoded = steps
            .iter()
            .filter(|s| matches!(s, Step::Decode(_)))
            .count();
        assert_eq!(stats.pictures, decoded as u64, "{name}");
    }
}

/// Hierarchical prediction names all seven references, some in the same slot, and hides frames
/// that `show_existing_frame` puts out later from their slots.
#[test]
fn names_references_and_shows_hidden_frames() {
    let (steps, _) = steps(&stream("access")).unwrap();
    let jobs: Vec<&Job> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(&**job),
            _ => None,
        })
        .collect();
    assert!(jobs.iter().any(|j| j.references.len() >= 4));
    assert!(jobs.iter().any(|j| !j.header.show_frame));
    // A frame shown by show_existing_frame: an output right after another output, or first.
    let mut last_decode = false;
    let mut existing = 0;
    for step in &steps {
        match step {
            Step::Output { .. } if !last_decode => existing += 1,
            _ => {}
        }
        last_decode = matches!(step, Step::Decode(_));
    }
    assert!(existing > 0);
    let first = jobs[0];
    assert_eq!(first.format.coded_extent, [64, 64]);
    assert_eq!(first.format.crop, [0, 0, 64, 64]);
    assert_eq!(first.format.bit_depth, 8);
    assert_eq!(first.setup.frame_type, 0);
}

/// 10-bit film grain: every frame shown has grain, which the GPU path leaves out and counts.
#[test]
fn counts_film_grain_left_out() {
    let (out, grain) = steps(&stream("grain")).unwrap();
    let Some(Step::Decode(job)) = out.first() else {
        panic!("no decode first");
    };
    assert_eq!(job.format.bit_depth, 10);
    assert!(job.header.film_grain.apply_grain);
    assert_eq!(grain.stats().grain_left_out, frames_shown("grain") as u64);
    let (_, plain) = steps(&stream("access")).unwrap();
    assert_eq!(plain.stats().grain_left_out, 0);
}

/// Tiles: 4 columns and 2 rows, each its own data.
#[test]
fn lays_out_every_tile() {
    let (steps, _) = steps(&stream("tiles")).unwrap();
    let Some(Step::Decode(job)) = steps.first() else {
        panic!("no decode first");
    };
    assert_eq!(job.tiles.len(), 8);
    assert!(
        job.tiles
            .windows(2)
            .all(|w| w[0].offset + w[0].size <= w[1].offset)
    );
}

/// High profile is refused as its first frame comes; so is a stream past the limits.
#[test]
fn refuses_what_the_gpu_path_does_not_decode() {
    let mut data = stream("access");
    // The first OBU after the temporal delimiter is the sequence header; seq_profile is the top
    // three bits of its payload.
    assert_eq!((data[2] >> 3) & 0xF, 1);
    data[4] = (data[4] & 0x1F) | (1 << 5);
    assert!(matches!(steps(&data), Err(DecodeError::Unsupported(_))));
    let limits = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    let mut stream_ = Stream::new(&limits);
    let data = stream("tiles");
    let units = temporal_units(&data, &Limits::default()).unwrap();
    let mut out = Vec::new();
    assert!(matches!(
        stream_.push(units[0], &mut out),
        Err(DecodeError::Limit(_))
    ));
}

/// A unit that can't be read is dropped, and the stream goes on as before it.
#[test]
fn drops_unreadable_units() {
    let data = stream("access");
    let limits = Limits::default();
    let units = temporal_units(&data, &limits).unwrap();
    let mut stream_ = Stream::new(&limits);
    let mut out = Vec::new();
    stream_.push(units[0], &mut out).unwrap();
    let before = out.len();
    let mut broken = units[1].to_vec();
    broken.truncate(broken.len() / 2);
    stream_.push(&broken, &mut out).unwrap();
    assert_eq!(out.len(), before);
    assert_eq!(stream_.stats().dropped_pictures, 1);
    stream_.push(units[1], &mut out).unwrap();
    assert!(out.len() > before);
    check(&out);
}

/// A stream cut at a frame after its key frame skips to the next key frame.
#[test]
fn skips_to_the_first_key_frame() {
    let data = stream("access");
    let limits = Limits::default();
    let units = temporal_units(&data, &limits).unwrap();
    // The first unit's temporal delimiter and sequence header, then the units after it.
    let header = 4 + usize::from(data[3]);
    let mut rest = data[..header].to_vec();
    rest.extend(units[1..].concat());
    let (steps, stream_) = steps(&rest).unwrap();
    check(&steps);
    assert!(stream_.stats().skipped_pictures > 0);
    let Some(Step::Decode(first)) = steps.first() else {
        panic!("no decode first");
    };
    assert_eq!(first.setup.frame_type, 0);
}

/// A temporal unit that changes the sequence header after a frame is dropped whole: its frame
/// would be handed on with a header it wasn't read under.
#[test]
fn drops_a_sequence_header_changed_after_a_frame() {
    let tiles = stream("tiles");
    let access = stream("access");
    let limits = Limits::default();
    let first = temporal_units(&tiles, &limits).unwrap()[0];
    // The access stream's sequence header OBU: after its two-byte temporal delimiter.
    let header = &access[2..4 + usize::from(access[3])];
    let mut unit = first.to_vec();
    unit.extend_from_slice(header);
    let mut stream_ = Stream::new(&limits);
    let mut out = Vec::new();
    stream_.push(&unit, &mut out).unwrap();
    assert!(out.is_empty());
    assert_eq!(stream_.stats().dropped_pictures, 1);
    // The same header again after the frame changes nothing, and the unit is read.
    let mut unit = first.to_vec();
    unit.extend_from_slice(&first[2..4 + usize::from(first[3])]);
    stream_.push(&unit, &mut out).unwrap();
    assert!(!out.is_empty());
}
