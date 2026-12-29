//! Reads any bytes as an MP4 or QuickTime file and walks each track's samples and key frames,
//! then the samples in its fragments: nothing panics, a file that reads has nonzero time scales,
//! samples come numbered in order, key frames come in increasing sample order, each within its
//! track's samples, and each fragment sample belongs to a track the movie has, numbered on from
//! that track's last. Reading every sample's data gives each the size its tables or fragment
//! say, from the tracks asked for. Each track's display matrix reads, one for each track with
//! the movie's IDs, and a rotation is a quarter turn or two; with the movie's matrix applied too,
//! each is of a track it has, and turns by half a turn at most. Its user data's chapter list, if it
//! has one, reads, no larger than the file.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use std::ops::ControlFlow;

use pieria_mp4::{displayed, each_sample, fragments, keyframes, matrices, read, samples};

fuzz_target!(|data: &[u8]| {
    let Ok(movie) = read(data, &Limits::default()) else {
        return;
    };
    assert!(movie.timescale != 0);
    let chapters = pieria_mp4::user_data(data, &Limits::default(), b"chpl");
    assert!(chapters.is_ok_and(|c| c.is_none_or(|c| c.len() < data.len())));
    let found = matrices(data, &Limits::default()).expect("a movie that reads has its matrices");
    let ids: Vec<u32> = movie.tracks.iter().map(|t| t.id).collect();
    assert_eq!(found.iter().map(|m| m.track).collect::<Vec<_>>(), ids);
    assert!(
        found
            .iter()
            .filter_map(|m| m.rotation())
            .all(|r| [0, 90, 180, -90].contains(&r))
    );
    // So do those with the movie's applied, though a damaged movie header may end the search.
    if let Ok(shown) = displayed(data, &Limits::default()) {
        assert!(shown.iter().all(|m| ids.contains(&m.track)));
        for m in shown {
            let _ = m.quarter_turn();
            let degrees = m.orientation().map_or(0, |o| o.rotation);
            assert!((-180..=180).contains(&degrees));
        }
    }
    // Track names and roles read for the tracks the movie has.
    let labels = pieria_mp4::labels(data, &Limits::default()).expect("a movie that reads has them");
    assert!(
        labels
            .iter()
            .all(|l| ids.contains(&l.track) && l.kinds.len() <= 32)
    );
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
    let mut last: Vec<(u32, u32)> = movie
        .tracks
        .iter()
        .map(|t| {
            (
                t.id,
                u32::try_from(t.sample_tables.sizes.count()).unwrap_or(u32::MAX),
            )
        })
        .collect();
    for sample in fragments(data, &movie, &Limits::default()).take(100_000) {
        let Ok(sample) = sample else { break };
        let (_, number) = last
            .iter_mut()
            .find(|(id, _)| *id == sample.track)
            .expect("a fragment sample of a track the movie has");
        assert_eq!(sample.sample.number, number.saturating_add(1));
        *number = sample.sample.number;
    }
    let ids: Vec<u32> = movie.tracks.iter().map(|t| t.id).collect();
    let mut seen = 0u32;
    let _ = each_sample(data, &movie, &ids, None, &Limits::default(), |s| {
        assert!(ids.contains(&s.track));
        assert_eq!(s.data.len() as u64, u64::from(s.sample.size));
        seen += 1;
        Ok(if seen < 100_000 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    });
});
