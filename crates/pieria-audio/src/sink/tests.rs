use std::cell::Cell;

use super::*;

/// Sends blocks of `lens` samples through a sink with `trim`, cutting the block at `cut` (its
/// index, samples dropped from its end, most kept) as a container would, and gives each block
/// handed out as its two channels' samples.
fn run(trim: Trim, lens: &[usize], cut: Option<(usize, u64, Option<u64>)>) -> Vec<Vec<i32>> {
    let mut out = Vec::new();
    let mut each = |audio: &Audio<'_>, _: &[u32]| {
        let Audio::Int(block) = audio else {
            return Ok(ControlFlow::Continue(()));
        };
        out.push(block.samples.to_vec());
        Ok(ControlFlow::Continue(()))
    };
    let mut sink = Sink::new(&mut each, trim);
    let mut next = 0;
    for (i, &len) in lens.iter().enumerate() {
        // Channel 0 counts up from where the block starts; channel 1 is its negative.
        let first: Vec<i32> = (next..next + len as i32).collect();
        let second: Vec<i32> = first.iter().map(|s| -s).collect();
        next += len as i32;
        let samples = [first, second].concat();
        let block = Block {
            sample_rate: 8000,
            bits_per_sample: 16,
            channels: 2,
            len,
            samples: &samples,
        };
        if let Some((_, tail, most)) = cut.filter(|c| c.0 == i) {
            sink.cut_next(tail, most);
        }
        if sink.send(&Audio::Int(block), &[0, 0]).unwrap().is_break() {
            break;
        }
    }
    out
}

#[test]
fn hands_blocks_on_whole_without_a_trim() {
    let out = run(Trim::default(), &[3, 2], None);
    assert_eq!(out, [vec![0, 1, 2, 0, -1, -2], vec![3, 4, -3, -4]]);
}

#[test]
fn drops_the_start_across_blocks_and_stops_after_what_it_keeps() {
    let trim = Trim {
        skip: 4,
        keep: Some(3),
    };
    let out = run(trim, &[3, 3, 3, 3], None);
    assert_eq!(out, [vec![4, 5, -4, -5], vec![6, -6]]);
}

#[test]
fn cuts_one_blocks_end_or_length() {
    let out = run(Trim::default(), &[4, 4, 4], Some((1, 3, None)));
    assert_eq!(out[1], [4, -4]);
    let out = run(Trim::default(), &[4, 4, 4], Some((1, 0, Some(2))));
    assert_eq!(out[1], [4, 5, -4, -5]);
    // Only the block it was set for.
    assert_eq!(out[2].len(), 8);
    // A cut longer than the block leaves nothing of it.
    let out = run(Trim::default(), &[4, 4], Some((0, 9, None)));
    assert_eq!(out, [vec![4, 5, 6, 7, -4, -5, -6, -7]]);
}

#[test]
fn counts_at_a_container_rate_follow_the_decoded_one() {
    // Counted at 4000 Hz, decoded at 8000 Hz (as HE-AAC's core and output): every count
    // doubles, the trim's and the cut's alike.
    let mut out = Vec::new();
    let mut each = |audio: &Audio<'_>, _: &[u32]| {
        if let Audio::Int(block) = audio {
            out.push(block.len);
        }
        Ok(ControlFlow::Continue(()))
    };
    let mut sink = Sink::new(
        &mut each,
        Trim {
            skip: 3,
            keep: Some(5),
        },
    );
    sink.counted_at(4000);
    let samples = [0i32; 16];
    let block = Block {
        sample_rate: 8000,
        bits_per_sample: 16,
        channels: 2,
        len: 8,
        samples: &samples,
    };
    assert!(
        sink.send(&Audio::Int(block), &[0, 0])
            .unwrap()
            .is_continue()
    );
    sink.cut_next(1, Some(3));
    assert!(
        sink.send(&Audio::Int(block), &[0, 0])
            .unwrap()
            .is_continue()
    );
    let handed_out = sink.samples;
    // 6 skipped and 2 kept; then the cut drops 2 from the end and keeps at most 6.
    assert_eq!(out, [2, 6]);
    assert_eq!(handed_out, 8);
}

/// Sends blocks of `len` samples whose containers place them at `times` (in milliseconds, at
/// 44.1 kHz), and gives where the sink tells each sits.
fn told(times: &[i64], len: usize) -> Vec<i64> {
    let cell = Cell::new(0);
    let mut at = Vec::new();
    let mut each = |_: &Audio<'_>, _: &[u32]| {
        at.push(cell.get());
        Ok(ControlFlow::Continue(()))
    };
    let mut sink = Sink::new(&mut each, Trim::default());
    sink.tell(&cell);
    let samples = vec![0i32; len];
    for &ms in times {
        sink.place(Placed {
            at: ms as f64 * 44.1,
            within: 22.05,
            frames_from: None,
        });
        let block = Block {
            sample_rate: 44_100,
            bits_per_sample: 16,
            channels: 1,
            len,
            samples: &samples,
        };
        assert!(sink.send(&Audio::Int(block), &[0]).unwrap().is_continue());
    }
    at
}

#[test]
fn block_times_narrow_down_where_blocks_sit() {
    // Blocks of 1,024 samples from sample 5 × 1,024, their times in whole milliseconds as a
    // muxer rounds them: the first is placed within half a millisecond, later ones exactly.
    let times: Vec<i64> = (5..40)
        .map(|k| (k as f64 * 1024.0 / 44.1).round() as i64)
        .collect();
    let at = told(&times, 1024);
    assert!((at[0] - 5 * 1024).abs() <= 22);
    for (k, &a) in at.iter().enumerate().skip(20) {
        assert_eq!(a, (k as i64 + 5) * 1024);
    }
}

#[test]
fn a_block_that_cant_follow_on_starts_again() {
    // A gap of a second after the tenth block: the eleventh is placed by its own time.
    let mut times: Vec<i64> = (0..10)
        .map(|k| (k as f64 * 1024.0 / 44.1).round() as i64)
        .collect();
    times.push(times[9] + 1_000);
    let at = told(&times, 1024);
    assert!((at[10] - (at[9] + 1024 + 44_100 - 1024)).abs() <= 44);
}
