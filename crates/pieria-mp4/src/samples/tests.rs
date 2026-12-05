use super::*;
use crate::tables::{ChunkRun, TimeRun};

/// Four samples of 1001 ticks, sizes 5 to 8, three in a chunk at byte 100 and one at 900;
/// only sample 3 a sync sample.
fn four() -> SampleTables {
    SampleTables {
        times: vec![TimeRun {
            count: 4,
            duration: 1001,
        }],
        sync_samples: Some(vec![3]),
        chunks: vec![ChunkRun {
            first_chunk: 1,
            samples_per_chunk: 3,
            description: 1,
        }],
        sizes: SampleSizes::Each(vec![5, 6, 7, 8]),
        chunk_offsets: vec![100, 900],
        ..SampleTables::default()
    }
}

#[test]
fn walks_every_sample_with_its_times_place_and_sync_flag() {
    let s: Vec<Sample> = samples(&four()).unwrap().map(Result::unwrap).collect();
    let summary: Vec<_> = s
        .iter()
        .map(|s| (s.number, s.decode_time, s.offset, s.size, s.sync))
        .collect();
    assert_eq!(
        summary,
        [
            (1, 0, 100, 5, false),
            (2, 1001, 105, 6, false),
            (3, 2002, 111, 7, true),
            (4, 3003, 900, 8, false),
        ]
    );
    assert!(
        s.iter()
            .all(|s| s.presentation_time == i64::try_from(s.decode_time).unwrap())
    );
}

#[test]
fn every_sample_syncs_without_a_sync_table() {
    let mut t = four();
    t.sync_samples = None;
    assert!(samples(&t).unwrap().all(|s| s.unwrap().sync));
}

#[test]
fn stops_at_the_first_error() {
    let mut t = four();
    t.chunk_offsets = vec![100];
    let results: Vec<_> = samples(&t).unwrap().collect();
    assert_eq!(results.len(), 4, "three samples, then the error");
    assert!(results[3].is_err(), "sample 4 has no chunk");
}
