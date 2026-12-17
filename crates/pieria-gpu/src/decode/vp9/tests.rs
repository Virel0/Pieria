use std::path::PathBuf;

use pieria_core::Limits;

use super::*;
use crate::decode::{Codec, DecodeError, Step};

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/vp9")
        .join(name)
}

/// The chunks of a VP9 stream of `pieria-headers`' tests (its `tests/files/vp9/make.sh` made
/// them with libvpx), as IVF stores them.
fn chunks(name: &str) -> Vec<Vec<u8>> {
    let data = std::fs::read(path(&format!("{name}.ivf"))).unwrap();
    let mut at = usize::from(u16::from_le_bytes([data[6], data[7]]));
    let mut out = Vec::new();
    while at + 12 <= data.len() {
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        out.push(data[at + 12..at + 12 + size].to_vec());
        at += 12 + size;
    }
    out
}

/// The sizes of the frames ffprobe puts out of a stream (its `.frames` file).
fn frames_shown(name: &str) -> Vec<[u32; 2]> {
    std::fs::read_to_string(path(&format!("{name}.frames")))
        .unwrap()
        .lines()
        .map(|l| {
            let (w, h) = l.split_once(',').unwrap();
            [w.parse().unwrap(), h.parse().unwrap()]
        })
        .collect()
}

/// The steps of a whole stream, or the refusal that stopped it.
fn steps(chunks: &[Vec<u8>]) -> Result<(Vec<Vp9Step>, Stream), DecodeError> {
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for chunk in chunks {
        stream.push(chunk, &mut steps)?;
    }
    Ok((steps, stream))
}

/// Checks every job as a driver needs it: slots below the count, an inter frame's references
/// each held by the reference slot its header names and none in its own slot, the bitstream a
/// whole frame; each output of a slot decoded into before, straight after a frame shown is
/// decoded. Gives the size of each frame put out.
fn check(steps: &[Vp9Step]) -> Vec<[u32; 2]> {
    let mut sizes = [[0u32; 2]; SLOTS as usize];
    let mut decoded = [false; SLOTS as usize];
    let mut shown = Vec::new();
    let mut pending: Option<u8> = None;
    for step in steps {
        match step {
            Step::Decode(job) => {
                assert_eq!(pending, None, "a frame shown wasn't put out first");
                assert!(job.slot < SLOTS);
                assert_eq!(job.format.codec, Codec::Vp9);
                assert!(!job.pictures.contains(&Some(job.slot)));
                let h = &job.header;
                match job.names {
                    None => assert!(h.intra()),
                    Some(names) => {
                        for (name, idx) in names.iter().zip(h.ref_frame_idx) {
                            assert_eq!(job.pictures[usize::from(idx)], Some(*name));
                            assert!(decoded[usize::from(*name)] && *name != job.slot);
                        }
                    }
                }
                let headers = h.uncompressed_size as usize + usize::from(h.compressed_size);
                assert!(job.bitstream.len() > headers);
                assert_eq!(job.format.crop, [0, 0, h.size[0], h.size[1]]);
                assert!(job.format.coded_extent[0] >= h.size[0]);
                sizes[usize::from(job.slot)] = h.size;
                decoded[usize::from(job.slot)] = true;
                pending = h.show_frame.then_some(job.slot);
            }
            Step::Output { slot, order, .. } => {
                assert!(decoded[usize::from(*slot)]);
                assert_eq!(*order as usize, shown.len());
                if let Some(p) = pending.take() {
                    assert_eq!(p, *slot);
                }
                shown.push(sizes[usize::from(*slot)]);
            }
            Step::Conceal { .. } => panic!("VP9 conceals nothing"),
        }
    }
    shown
}

#[test]
fn puts_out_the_frames_ffmpeg_does() {
    for name in [
        "altref",
        "ten-bit",
        "segments",
        "resilient",
        "tiles",
        "tile-rows",
        "odd",
        "lossless",
    ] {
        let (steps, stream) = steps(&chunks(name)).unwrap();
        assert_eq!(check(&steps), frames_shown(name), "{name}");
        let stats = stream.stats();
        assert_eq!(stats.dropped_pictures, 0);
        assert_eq!(stats.skipped_pictures, 0);
        let decoded = steps
            .iter()
            .filter(|s| matches!(s, Step::Decode(_)))
            .count();
        assert_eq!(stats.pictures, decoded as u64);
    }
}

#[test]
fn decodes_hidden_frames_without_putting_them_out() {
    let (steps, _) = steps(&chunks("altref")).unwrap();
    let hidden = steps
        .iter()
        .filter(|s| matches!(s, Step::Decode(j) if !j.header.show_frame))
        .count();
    assert!(hidden > 0);
}

#[test]
fn describes_the_format_of_profiles_0_and_2() {
    let (ten, _) = steps(&chunks("ten-bit")).unwrap();
    let Step::Decode(job) = &ten[0] else { panic!() };
    assert_eq!((job.format.profile_idc, job.format.bit_depth), (2, 10));
    assert_eq!(job.format.coded_extent, [128, 96]);
    assert_eq!(
        (job.format.slots, job.format.references),
        (SLOTS, REFERENCES)
    );
    let (odd, _) = steps(&chunks("odd")).unwrap();
    let Step::Decode(job) = &odd[0] else { panic!() };
    assert_eq!((job.format.profile_idc, job.format.bit_depth), (0, 8));
    assert_eq!(job.format.crop, [0, 0, 33, 17]);
}

#[test]
fn refuses_what_the_gpu_path_doesnt_decode() {
    for name in ["four-four-four", "twelve-bit"] {
        assert!(
            matches!(steps(&chunks(name)), Err(DecodeError::Unsupported(_))),
            "{name}"
        );
    }
}

#[test]
fn skips_frames_before_the_first_key_frame_and_drops_unreadable_ones() {
    let mut all = chunks("altref");
    let first = all.remove(0);
    let (steps_before, stream) = steps(&all[..3]).unwrap();
    assert!(steps_before.is_empty());
    assert!(stream.stats().skipped_pictures >= 3);
    let mut broken = all[0].clone();
    broken[0] = 0;
    // The broken frame is lost, and every frame after it (the rest of its superframe, the next
    // chunk) with it; the key frame again starts over.
    let (after, stream) =
        steps(&[first.clone(), broken, all[1].clone(), first, all[1].clone()]).unwrap();
    let stats = stream.stats();
    assert!(stats.dropped_pictures >= 2);
    assert_eq!(stats.missing_references, stats.dropped_pictures - 1);
    // Both key frames are put out, then the inter frame's chunk after the second.
    assert!(check(&after).len() >= 3);
}

#[test]
fn bounds_each_frame_by_the_limits() {
    let limits = Limits {
        max_allocation: 128 * 96 * 3 - 1,
        ..Limits::default()
    };
    let mut stream = Stream::new(&limits);
    let refused = stream.push(&chunks("altref")[0], &mut Vec::new());
    assert!(matches!(refused, Err(DecodeError::Limit(_))));
}

#[test]
fn reports_the_tag_of_the_chunk_a_frame_is_shown_from() {
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for (i, chunk) in chunks("altref").iter().enumerate() {
        stream.set_tag(Some(i as u64));
        stream.push(chunk, &mut steps).unwrap();
    }
    let tags: Vec<u64> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Output { tag, .. } => *tag,
            _ => None,
        })
        .collect();
    assert_eq!(tags, (0..24).collect::<Vec<_>>());
}

#[test]
fn counts_frames_lost_to_a_damaged_frames_references() {
    let all = chunks("odd");
    // The key frame with its compressed header's marker bit set: its header reads, so every
    // reference slot it would have refreshed is emptied, and the inter frame after it is lost.
    let mut damaged = all[0].clone();
    let mut headers = pieria_headers::vp9::Stream::new();
    let Some(pieria_headers::vp9::Frame::Decode { header, .. }) = headers.frame(&all[0]).unwrap()
    else {
        panic!()
    };
    damaged[header.uncompressed_size as usize] = 0xFF;
    let (steps, stream) = steps(&[all[0].clone(), damaged, all[1].clone()]).unwrap();
    let stats = stream.stats();
    assert!(stats.dropped_pictures >= 2);
    assert_eq!(stats.missing_references, stats.dropped_pictures - 1);
    assert_eq!(check(&steps).len(), 1);
}
