//! Reads any bytes as an AVI file, its index and its data chunks: nothing panics, a file that
//! reads has streams the chunk codes can number, every indexed chunk lies inside the data, and
//! chunks come only from the streams asked for, never empty, each stream's on its clock moving
//! forward. Each stream's keyframes come in decode order, its parameter sets are no larger than
//! the file, and H.264's and HEVC's presentation orders give every decode time handed to them
//! back once as a frame's and once as a presentation time.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use std::ops::ControlFlow;

use pieria_avi::{
    FrameOrder, VideoCodec, each_chunk, frames_in_chunk, is_keyframe, keyframes, parameter_sets,
    read, read_index,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let Ok(avi) = read(data, &limits) else {
        return;
    };
    assert!(avi.streams.len() <= 100);
    let Ok(index) = read_index(data, &avi, &limits) else {
        return;
    };
    assert_eq!(index.streams.len(), avi.streams.len());
    for entries in &index.streams {
        for e in entries {
            assert!(e.offset + u64::from(e.size) <= data.len() as u64);
        }
    }
    for stream in 0..avi.streams.len() {
        if let Ok(keys) = keyframes(data, &avi, &index, stream, &limits) {
            assert!(keys.windows(2).all(|w| w[0].decode <= w[1].decode));
        }
        if let Ok(sets) = parameter_sets(data, &avi, &index, stream, &limits) {
            assert!(sets.len() <= data.len());
        }
    }
    let mut orders = [VideoCodec::H264, VideoCodec::Hevc]
        .map(|codec| FrameOrder::new(codec, &[], limits).unwrap());
    let mut given = Vec::new();
    let mut shown = [Vec::new(), Vec::new()];
    let wanted: Vec<usize> = (0..avi.streams.len()).step_by(2).collect();
    let mut clocks = vec![0u64; avi.streams.len()];
    let mut seen = 0u32;
    let _ = each_chunk(data, &avi, &index, &wanted, 0, &limits, |c| {
        assert!(wanted.contains(&c.stream));
        assert!(!c.data.is_empty());
        let clock = &mut clocks[c.stream];
        assert!(c.time >= *clock);
        *clock = c.time;
        let _ = is_keyframe(&avi.streams[c.stream], &c.data);
        if given.len() < 1000 {
            given.push(c.time + given.len() as u64 * (1 << 40));
            for (order, shown) in orders.iter_mut().zip(&mut shown) {
                shown.extend(order.push(*given.last().unwrap(), &c.data));
            }
        }
        let _ = frames_in_chunk(&c.data);
        seen += 1;
        Ok(if seen < 100_000 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    });
    given.sort_unstable();
    for (mut order, mut shown) in orders.into_iter().zip(shown) {
        shown.extend(order.finish());
        let mut decoded: Vec<u64> = shown.iter().map(|&(d, _)| d).collect();
        let mut times: Vec<u64> = shown.iter().map(|&(_, t)| t).collect();
        decoded.sort_unstable();
        times.sort_unstable();
        assert_eq!(decoded, given);
        assert_eq!(times, given);
    }
});
