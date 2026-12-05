//! Rebuilds the HLS output `tests/files/make.sh` had ffmpeg write: reads each file with
//! `pieria-mp4`, writes an init segment from its tracks and a fragment from each of ffmpeg's
//! chunks' samples, and checks them against ffmpeg's bytes. Each rebuilt file is left in
//! cargo's temporary folder for integration tests (`target/tmp`), for ffprobe to compare.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::Range;

use pieria_core::Limits;
use pieria_fmp4::{
    AudioCodec, DolbyVision, ExtraBox, Sample, SampleEntry, TrackRun, TrackSetup, VideoCodec,
    fragment, init_segment,
};
use pieria_mp4::{EntryKind, FragmentSample, Language, Movie, Track};

const FILES: [&str; 9] = [
    "hevc-aac.mp4",
    "hevc-ac3.mp4",
    "hevc-eac3.mp4",
    "hevc-flac.mp4",
    "hevc-opus.mp4",
    "hevc-alac.mp4",
    "hevc-mp3.mp4",
    "hevc-dolby-vision.mp4",
    "h264-aac.mp4",
];

fn read(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// The top-level boxes of `data`: each one's type and where it lies.
fn top_level(data: &[u8]) -> Vec<([u8; 4], Range<usize>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= data.len() {
        let size = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        out.push((data[at + 4..at + 8].try_into().unwrap(), at..at + size));
        at += size;
    }
    out
}

/// ffmpeg's init segment and chunks: the file up to its first `styp`, then from each `styp` to
/// the next.
fn split(file: &[u8]) -> (Range<usize>, Vec<Range<usize>>) {
    let starts: Vec<usize> = top_level(file)
        .into_iter()
        .filter(|(kind, _)| kind == b"styp")
        .map(|(_, r)| r.start)
        .collect();
    let ends = starts.iter().skip(1).copied().chain([file.len()]);
    let chunks = starts.iter().zip(ends).map(|(&s, e)| s..e).collect();
    (0..starts[0], chunks)
}

/// The setup that writes `track` as ffmpeg's init segment holds it.
fn setup(track: &Track) -> TrackSetup {
    let entry = &track.entries[0];
    let config = |kind: &[u8; 4]| entry.atom(kind).unwrap().to_vec();
    let dv_kind = [*b"dvcC", *b"dvvC", *b"dvwC"]
        .into_iter()
        .find(|k| entry.atom(k).is_some());
    let codec_entry = match (&entry.kind, &entry.format.bytes()) {
        (EntryKind::Video { width, height, .. }, format) => SampleEntry::Video {
            width: *width,
            height: *height,
            codec: match format {
                b"avc1" => VideoCodec::Avc {
                    config: config(b"avcC"),
                },
                _ => VideoCodec::Hevc {
                    config: config(b"hvcC"),
                    dolby_vision: dv_kind.map(|kind| DolbyVision {
                        kind,
                        record: config(&kind),
                    }),
                },
            },
        },
        (
            EntryKind::Audio {
                channels,
                sample_size,
                ..
            },
            format,
        ) => SampleEntry::Audio {
            sample_rate: track.timescale,
            channels: *channels,
            sample_size: *sample_size,
            codec: match format {
                b"mp4a" => AudioCodec::Mp4a {
                    esds: config(b"esds"),
                },
                b"ac-3" => AudioCodec::Ac3 {
                    dac3: config(b"dac3"),
                },
                b"ec-3" => AudioCodec::Eac3 {
                    dec3: config(b"dec3"),
                },
                b"fLaC" => AudioCodec::Flac {
                    dfla: config(b"dfLa"),
                },
                b"alac" => AudioCodec::Alac {
                    config: config(b"alac"),
                },
                b"Opus" => AudioCodec::Opus {
                    dops: config(b"dOps"),
                },
                other => panic!("no test for {other:?}"),
            },
        },
        (other, _) => panic!("no test for {other:?}"),
    };
    let own = [
        b"hvcC", b"avcC", b"esds", b"dac3", b"dec3", b"dfLa", b"alac", b"dOps",
    ];
    let extra = entry
        .extra
        .iter()
        .filter(|a| !own.contains(&&a.kind.bytes()) && Some(a.kind.bytes()) != dv_kind)
        .map(|a| ExtraBox {
            kind: a.kind.bytes(),
            body: a.data.clone(),
        })
        .collect();
    TrackSetup {
        id: track.id,
        timescale: track.timescale,
        language: match &track.language {
            Language::Iso639(code) => Some(code.as_bytes().try_into().unwrap()),
            _ => None,
        },
        entry: codec_entry,
        extra,
    }
}

/// The fragment Pieria writes from the samples ffmpeg put in `chunk` of `file`.
fn rebuild_fragment(
    file: &[u8],
    movie: &Movie,
    samples: &[FragmentSample],
    sequence: u32,
    chunk: &Range<usize>,
) -> Vec<u8> {
    let inside: Vec<&FragmentSample> = samples
        .iter()
        .filter(|s| chunk.contains(&(s.sample.offset as usize)))
        .collect();
    // The tracks in the order their data comes in the chunk, as ffmpeg's track fragments are.
    let mut order: Vec<u32> = Vec::new();
    for s in &inside {
        if !order.contains(&s.track) {
            order.push(s.track);
        }
    }
    assert!(
        order
            .iter()
            .all(|t| movie.tracks.iter().any(|m| m.id == *t))
    );
    let owned: Vec<(u32, u64, Vec<Sample<'_>>)> = order
        .iter()
        .map(|&track| {
            let mine: Vec<&&FragmentSample> = inside.iter().filter(|s| s.track == track).collect();
            let samples = mine
                .iter()
                .map(|f| {
                    let s = f.sample;
                    let at = s.offset as usize;
                    Sample {
                        data: &file[at..at + s.size as usize],
                        duration: f.duration,
                        composition_offset: i32::try_from(
                            s.presentation_time - i64::try_from(s.decode_time).unwrap(),
                        )
                        .unwrap(),
                        sync: s.sync,
                    }
                })
                .collect();
            (track, mine[0].sample.decode_time, samples)
        })
        .collect();
    let runs: Vec<TrackRun<'_>> = owned
        .iter()
        .map(|(track, base, samples)| TrackRun {
            track_id: *track,
            base_decode_time: *base,
            samples,
        })
        .collect();
    fragment(sequence, &runs).unwrap()
}

#[test]
fn every_fragment_is_ffmpegs_byte_for_byte() {
    let out = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("fmp4");
    std::fs::create_dir_all(&out).unwrap();
    for name in FILES {
        let file = read(name);
        let limits = Limits::default();
        let movie = pieria_mp4::read(&file[..], &limits).unwrap();
        let samples: Vec<FragmentSample> = pieria_mp4::fragments(&file[..], &movie, &limits)
            .collect::<Result<_, _>>()
            .unwrap();
        let (init, chunks) = split(&file);
        let setups: Vec<TrackSetup> = movie.tracks.iter().map(setup).collect();
        let mut rebuilt = init_segment(&setups).unwrap();
        same_boxes(&rebuilt, &file[init], name);
        for (i, chunk) in chunks.iter().enumerate() {
            let sequence = u32::try_from(i).unwrap() + 1;
            let bytes = rebuild_fragment(&file, &movie, &samples, sequence, chunk);
            assert!(bytes == file[chunk.clone()], "{name}, chunk {i}");
            rebuilt.extend(bytes);
        }
        std::fs::write(out.join(name), rebuilt).unwrap();
    }
}

/// The leaf boxes of `data` with their paths, sorted, for comparing init segments whatever
/// order their boxes come in.
fn leaves(data: &[u8], path: &str, out: &mut Vec<(String, Vec<u8>)>) {
    const CONTAINERS: [&[u8; 4]; 7] = [
        b"moov", b"trak", b"mdia", b"minf", b"dinf", b"stbl", b"mvex",
    ];
    for (kind, range) in top_level(data) {
        let name = format!("{path}/{}", kind.escape_ascii());
        let body = &data[range.start + 8..range.end];
        let fixed = match &kind {
            b"hvc1" | b"dvh1" | b"avc1" => Some(78),
            b"mp4a" | b"ac-3" | b"ec-3" | b"fLaC" | b"alac" | b"Opus" if path.ends_with("stsd") => {
                Some(28)
            }
            b"stsd" => Some(8),
            _ => None,
        };
        if CONTAINERS.contains(&&kind) {
            leaves(body, &name, out);
        } else if let Some(fixed) = fixed {
            out.push((format!("{name}+fixed"), body[..fixed].to_vec()));
            leaves(&body[fixed..], &name, out);
        } else {
            out.push((name, body.to_vec()));
        }
    }
}

/// Checks that Pieria's init segment has ffmpeg's boxes with ffmpeg's bodies, but for what
/// differs on purpose: ffmpeg's encoder tag (`udta`), its next track ID, compressor names and
/// handler names, which it copies from the source.
fn same_boxes(mine: &[u8], ffmpegs: &[u8], name: &str) {
    let normalised = |data: &[u8]| {
        let mut out = Vec::new();
        leaves(data, "", &mut out);
        out.retain(|(path, _)| !path.starts_with("/moov/udta"));
        for (path, body) in &mut out {
            if path.ends_with("/mvhd") {
                body.truncate(body.len() - 4);
            }
            if path.ends_with("/hdlr") {
                body.truncate(20);
            }
            if ["hvc1+fixed", "dvh1+fixed", "avc1+fixed"]
                .iter()
                .any(|v| path.ends_with(v))
            {
                body[42..74].fill(0);
            }
        }
        out.sort();
        out
    };
    assert_eq!(normalised(mine), normalised(ffmpegs), "{name}");
}
