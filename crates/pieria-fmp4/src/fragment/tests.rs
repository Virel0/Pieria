use super::*;
use crate::init_segment;
use crate::testing::{read_back, tracks};

/// What a sample should read back as: its track, decode and presentation times, data, key
/// frame flag and duration.
#[derive(Debug, PartialEq, Eq)]
struct Expected {
    track: u32,
    decode: u64,
    presentation: i64,
    data: Vec<u8>,
    sync: bool,
    duration: u32,
}

/// The samples of `fragments` (each a list of runs), as they should read back, in file order.
fn expected(fragments: &[Vec<TrackRun<'_>>]) -> Vec<Expected> {
    let mut out = Vec::new();
    for runs in fragments {
        for run in runs {
            let mut decode = run.base_decode_time;
            for s in run.samples {
                out.push(Expected {
                    track: run.track_id,
                    decode,
                    presentation: i64::try_from(decode)
                        .unwrap_or(i64::MAX)
                        .saturating_add(i64::from(s.composition_offset)),
                    data: s.data.to_vec(),
                    sync: s.sync,
                    duration: s.duration,
                });
                decode = decode.saturating_add(u64::from(s.duration));
            }
        }
    }
    out
}

/// Writes the init segment and `fragments`, reads them back, and checks every sample.
fn round_trip(fragments: &[Vec<TrackRun<'_>>]) {
    let mut file = init_segment(&tracks()).unwrap();
    for (i, runs) in fragments.iter().enumerate() {
        file.extend(fragment(u32::try_from(i).unwrap() + 1, runs).unwrap());
    }
    let (_, samples) = read_back(&file);
    let got: Vec<Expected> = samples
        .iter()
        .map(|f| {
            let at = usize::try_from(f.sample.offset).unwrap();
            let size = usize::try_from(f.sample.size).unwrap();
            Expected {
                track: f.track,
                decode: f.sample.decode_time,
                presentation: f.sample.presentation_time,
                data: file[at..at + size].to_vec(),
                sync: f.sample.sync,
                duration: f.duration,
            }
        })
        .collect();
    assert_eq!(got, expected(fragments));
}

fn sample(data: &[u8], duration: u32, composition_offset: i32, sync: bool) -> Sample<'_> {
    Sample {
        data,
        duration,
        composition_offset,
        sync,
    }
}

#[test]
fn video_and_audio_read_back_sample_for_sample() {
    // A key frame, then B-frames shown before the next P-frame, with durations of 41 and 42 ms
    // at 16000 ticks a second, as from a Matroska source; then AAC frames of 1024 samples.
    let video = [
        sample(b"key frame", 656, 1328, true),
        sample(b"P", 672, 2672, false),
        sample(b"B1", 672, 0, false),
        sample(b"B2", 656, 656, false),
    ];
    let audio = [
        sample(b"aac 1", 1024, 0, true),
        sample(b"aac 2", 1024, 0, true),
        sample(b"aac three", 1024, 0, true),
    ];
    let later_video = [sample(b"next key", 672, 1344, true)];
    let later_audio = [sample(b"aac 4", 1024, 0, true), sample(b"x", 1000, 0, true)];
    round_trip(&[
        vec![
            TrackRun {
                track_id: 1,
                base_decode_time: 158_672,
                samples: &video,
            },
            TrackRun {
                track_id: 2,
                base_decode_time: 479_000,
                samples: &audio,
            },
        ],
        vec![
            TrackRun {
                track_id: 2,
                base_decode_time: 482_072,
                samples: &later_audio,
            },
            TrackRun {
                track_id: 1,
                base_decode_time: 161_328,
                samples: &later_video,
            },
        ],
    ]);
}

#[test]
fn the_layout_is_ffmpegs() {
    let video = [
        sample(&[0xAA; 3], 656, 1328, true),
        sample(&[0xBB; 2], 672, 0, false),
    ];
    let audio = [
        sample(&[0xCC; 4], 1024, 0, true),
        sample(&[0xDD; 4], 1024, 0, true),
    ];
    let bytes = fragment(
        5,
        &[
            TrackRun {
                track_id: 1,
                base_decode_time: 0x2_6BD0,
                samples: &video,
            },
            TrackRun {
                track_id: 2,
                base_decode_time: 0x7_4F10,
                samples: &audio,
            },
        ],
    )
    .unwrap();
    let hex = |s: &str| -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    };
    let want = hex("00000018 73747970 6d736468 00000000 6d736468 6d736978
         000000cc 6d6f6f66
           00000010 6d666864 00000000 00000005
           00000068 74726166
             0000001c 74666864 00020038 00000001 00000290 00000003 01010000
             00000014 74666474 01000000 00000000 00026bd0
             00000030 7472756e 00000b05 00000002 000000d4 02000000
               00000290 00000003 00000530  000002a0 00000002 00000000
           0000004c 74726166
             0000001c 74666864 00020038 00000002 00000400 00000004 02000000
             00000014 74666474 01000000 00000000 00074f10
             00000014 7472756e 00000001 00000002 000000d9
         00000015 6d646174 aaaaaabb bbcccccc ccdddddd dd");
    assert_eq!(bytes, want);
}

#[test]
fn negative_composition_offsets_make_the_run_version_1() {
    let video = [
        sample(b"I", 512, -1024, true),
        sample(b"P", 512, -512, false),
    ];
    let runs = vec![TrackRun {
        track_id: 1,
        base_decode_time: 0,
        samples: &video,
    }];
    let bytes = fragment(1, &runs).unwrap();
    let at = bytes.windows(4).position(|w| w == b"trun").unwrap();
    assert_eq!(bytes[at + 4], 1);
    round_trip(&[runs]);
}

#[test]
fn a_lone_sample_and_a_fragment_not_starting_on_a_key_frame() {
    let lone = [sample(b"only", 100, 0, true)];
    let late = [sample(b"P", 100, 0, false), sample(b"B", 100, 0, false)];
    let mixed = [sample(b"P", 100, 0, false), sample(b"I", 100, 0, true)];
    round_trip(&[
        vec![TrackRun {
            track_id: 1,
            base_decode_time: 0,
            samples: &lone,
        }],
        vec![TrackRun {
            track_id: 1,
            base_decode_time: 100,
            samples: &late,
        }],
        vec![TrackRun {
            track_id: 1,
            base_decode_time: 300,
            samples: &mixed,
        }],
    ]);
}

#[test]
fn empty_runs_are_left_out() {
    let audio = [sample(b"a", 1024, 0, true)];
    let runs = [
        TrackRun {
            track_id: 1,
            base_decode_time: 9,
            samples: &[],
        },
        TrackRun {
            track_id: 2,
            base_decode_time: 0,
            samples: &audio,
        },
    ];
    let bytes = fragment(1, &runs).unwrap();
    assert_eq!(bytes.windows(4).filter(|w| w == b"traf").count(), 1);
    round_trip(&[vec![runs[1]]]);
}

#[test]
fn refuses_what_it_cant_write() {
    let invalid = |what| Err(Error::Invalid { at: 0, what });
    let run = |track_id, samples| TrackRun {
        track_id,
        base_decode_time: 0,
        samples,
    };
    let two_keys = [
        sample(b"I", 1, 0, true),
        sample(b"P", 1, 0, false),
        sample(b"I", 1, 0, true),
    ];
    let one = [sample(b"a", 1, 0, true)];
    assert_eq!(fragment(1, &[]), invalid("a fragment without samples"));
    assert_eq!(
        fragment(1, &[run(1, &[])]),
        invalid("a fragment without samples")
    );
    assert_eq!(fragment(1, &[run(0, &one)]), invalid("a track ID of 0"));
    assert_eq!(
        fragment(1, &[run(1, &one), run(1, &one)]),
        invalid("two runs for the same track in one fragment")
    );
    assert_eq!(
        fragment(1, &[run(1, &two_keys)]),
        Err(Error::Unsupported {
            at: 0,
            what: "a track run with a key frame after its first sample"
        })
    );
}

#[test]
fn extreme_times_and_sizes_dont_panic() {
    let huge = [
        sample(b"", u32::MAX, i32::MIN, true),
        sample(b"", u32::MAX, i32::MAX, true),
        sample(&[], 0, 0, true),
    ];
    let runs = vec![TrackRun {
        track_id: u32::MAX,
        base_decode_time: u64::MAX - 1,
        samples: &huge,
    }];
    let bytes = fragment(u32::MAX, &runs).unwrap();
    assert!(bytes.ends_with(b"\0\0\0\x08mdat"));
    let runs = vec![TrackRun {
        track_id: 1,
        base_decode_time: u64::MAX / 2,
        samples: &huge,
    }];
    round_trip(&[runs]);
}

/// A small generator of pseudo-random numbers (xorshift), so the cases below are the same on
/// every run.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Up to three fragments of up to five samples for each of two tracks, any sizes, durations,
/// composition offsets and key frame flags, their data taken from `pool`.
fn random_fragments<'a>(n: &mut Numbers, pool: &'a [u8]) -> Vec<Vec<(u32, u64, Vec<Sample<'a>>)>> {
    let mut sample = || {
        let start = n.below(pool.len() as u64) as usize;
        let len = (n.below(64) as usize).min(pool.len() - start);
        let duration = match n.below(4) {
            0 => 0,
            1 => u32::MAX,
            _ => n.below(5000) as u32,
        };
        let offset = match n.below(4) {
            0 => 0,
            1 => n.below(20_000) as i32 - 10_000,
            _ => n.next() as i32,
        };
        let sync = n.below(3) == 0;
        (start, len, duration, offset, sync)
    };
    let mut fragments = Vec::new();
    for _ in 0..3 {
        let mut runs = Vec::new();
        for track in 1..=2 {
            let count = sample().0 % 6;
            // Mostly as video and audio come in HLS chunks: a key frame then none, or all key
            // frames; else any flags at all.
            let shape = sample().0 % 3;
            let samples = (0..count)
                .map(|i| {
                    let (start, len, duration, offset, sync) = sample();
                    Sample {
                        data: &pool[start..start + len],
                        duration,
                        composition_offset: offset,
                        sync: match shape {
                            0 => i == 0,
                            1 => true,
                            _ => sync,
                        },
                    }
                })
                .collect();
            runs.push((track, sample().0 as u64 * 1_000_003, samples));
        }
        fragments.push(runs);
    }
    fragments
}

/// Whether `fragment` may refuse `runs` with `e`: for having no samples, or a key frame after a
/// run's first sample.
fn refused_for_a_stated_reason(runs: &[TrackRun<'_>], e: &Error) -> bool {
    let no_samples = runs.iter().all(|r| r.samples.is_empty());
    let key_inside = runs
        .iter()
        .any(|r| r.samples.len() > 2 && r.samples[2..].iter().any(|s| s.sync != r.samples[1].sync));
    no_samples
        && *e
            == Error::Invalid {
                at: 0,
                what: "a fragment without samples",
            }
        || key_inside
            && *e
                == Error::Unsupported {
                    at: 0,
                    what: "a track run with a key frame after its first sample",
                }
}

#[test]
fn any_samples_either_read_back_or_are_refused_for_a_stated_reason() {
    let mut n = Numbers(0x9E37_79B9_7F4A_7C15);
    let pool: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    for _ in 0..1000 {
        let owned = random_fragments(&mut n, &pool);
        let fragments: Vec<Vec<TrackRun<'_>>> = owned
            .iter()
            .map(|runs| {
                runs.iter()
                    .map(|(track, base, samples)| TrackRun {
                        track_id: *track,
                        base_decode_time: *base,
                        samples,
                    })
                    .collect()
            })
            .collect();
        let results: Vec<_> = fragments.iter().map(|runs| fragment(1, runs)).collect();
        if results.iter().all(Result::is_ok) {
            round_trip(&fragments);
            continue;
        }
        for (runs, result) in fragments.iter().zip(results) {
            if let Err(e) = result {
                assert!(refused_for_a_stated_reason(runs, &e), "{e:?} for {runs:?}");
            }
        }
    }
}
