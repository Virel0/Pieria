use super::*;
use crate::tables::{ChunkRun, OffsetRun, SampleSizes, TimeRun};

/// Six samples of 512 ticks: two in a chunk at byte 1000, four in a chunk at byte 5000; the
/// first shown 1024 ticks after it's decoded; samples 1 and 4 are key frames.
fn six() -> SampleTables {
    SampleTables {
        times: vec![TimeRun {
            count: 6,
            duration: 512,
        }],
        composition_offsets: vec![
            OffsetRun {
                count: 1,
                offset: 1024,
            },
            OffsetRun {
                count: 5,
                offset: 0,
            },
        ],
        sync_samples: Some(vec![1, 4]),
        chunks: vec![
            ChunkRun {
                first_chunk: 1,
                samples_per_chunk: 2,
                description: 1,
            },
            ChunkRun {
                first_chunk: 2,
                samples_per_chunk: 4,
                description: 1,
            },
        ],
        sizes: SampleSizes::Each(vec![10, 20, 30, 40, 50, 60]),
        chunk_offsets: vec![1000, 5000],
        at: 77,
    }
}

#[test]
fn finds_key_frames_with_their_times_and_places() {
    assert_eq!(
        keyframes(&six(), &Limits::default()).unwrap(),
        vec![
            Keyframe {
                sample: 1,
                decode_time: 0,
                presentation_time: 1024,
                offset: 1000,
                size: 10
            },
            // Sample 4 is the second in the second chunk: 5000 + 30.
            Keyframe {
                sample: 4,
                decode_time: 1536,
                presentation_time: 1536,
                offset: 5030,
                size: 40
            },
        ]
    );
}

#[test]
fn without_a_sync_table_every_sample_is_a_key_frame() {
    let mut t = six();
    t.sync_samples = None;
    t.sizes = SampleSizes::Constant {
        size: 100,
        count: 6,
    };
    let keys = keyframes(&t, &Limits::default()).unwrap();
    assert_eq!(keys.len(), 6);
    assert_eq!(
        keys.iter().map(|k| k.offset).collect::<Vec<_>>(),
        [1000, 1100, 5000, 5100, 5200, 5300]
    );
    assert_eq!(
        keyframes(&SampleTables::default(), &Limits::default()).unwrap(),
        [],
        "a fragmented file's tables are empty"
    );
}

#[test]
fn tables_that_disagree_are_refused_at_the_sample_tables_position() {
    let mut short_times = six();
    short_times.times = vec![TimeRun {
        count: 5,
        duration: 512,
    }];
    assert!(matches!(
        keyframes(&short_times, &Limits::default()),
        Err(Error::Invalid { at: 77, .. })
    ));
    let mut few_chunks = six();
    few_chunks.chunk_offsets = vec![1000];
    assert!(matches!(
        keyframes(&few_chunks, &Limits::default()),
        Err(Error::Invalid { at: 77, .. })
    ));
    let mut late_start = six();
    late_start.chunks[0].first_chunk = 2;
    assert!(keyframes(&late_start, &Limits::default()).is_err());
    let mut no_sizes = six();
    no_sizes.sizes = SampleSizes::Each(vec![10, 20]);
    assert!(
        keyframes(&no_sizes, &Limits::default()).is_err(),
        "times for six samples, sizes for two"
    );
}

#[test]
fn a_run_of_empty_chunks_ends_in_an_error_not_a_loop() {
    let mut t = six();
    t.chunks = vec![ChunkRun {
        first_chunk: 1,
        samples_per_chunk: 0,
        description: 1,
    }];
    assert!(keyframes(&t, &Limits::default()).is_err());
}

#[test]
fn a_table_claiming_millions_of_key_frames_stops_at_the_limits() {
    // Eight million samples of one size in one chunk, no sync table: every one a key frame.
    let t = SampleTables {
        times: vec![TimeRun {
            count: 8_000_000,
            duration: 1,
        }],
        chunks: vec![ChunkRun {
            first_chunk: 1,
            samples_per_chunk: 8_000_000,
            description: 1,
        }],
        sizes: SampleSizes::Constant {
            size: 1,
            count: 8_000_000,
        },
        chunk_offsets: vec![0],
        ..SampleTables::default()
    };
    // At 40 bytes each that's 320 MB, past the 64 MiB one allocation may take.
    assert!(matches!(
        keyframes(&t, &Limits::default()),
        Err(Error::TooLarge { .. })
    ));
    let roomy = Limits {
        max_allocation: u64::MAX,
        ..Limits::default()
    };
    assert_eq!(keyframes(&t, &roomy).unwrap().len(), 8_000_000);
}
