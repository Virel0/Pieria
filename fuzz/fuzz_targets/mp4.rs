//! Reads any bytes as an MP4 or QuickTime file and walks each track's samples and key frames:
//! nothing panics, a file that reads has nonzero time scales, samples come numbered in order,
//! and key frames come in increasing sample order, each within its track's samples.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_mp4::{keyframes, read, samples};

fuzz_target!(|data: &[u8]| {
    let Ok(movie) = read(data, &Limits::default()) else {
        return;
    };
    assert!(movie.timescale != 0);
    for track in &movie.tracks {
        assert!(track.timescale != 0);
        if let Ok(walk) = samples(&track.sample_tables) {
            for (i, sample) in walk.take(100_000).enumerate() {
                let Ok(sample) = sample else { break };
                assert_eq!(sample.number as usize, i + 1);
            }
        }
        if let Ok(keys) = keyframes(&track.sample_tables, &Limits::default()) {
            let total = track.sample_tables.sizes.count();
            assert!(keys.windows(2).all(|w| w[0].sample < w[1].sample));
            assert!(
                keys.iter()
                    .all(|k| k.sample >= 1 && u64::from(k.sample) <= total)
            );
        }
    }
});
