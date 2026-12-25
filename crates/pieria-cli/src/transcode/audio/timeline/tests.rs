use super::*;

/// What comes out of blocks of 480 samples at 48 kHz, 10 ms each, holding 1, 2, 3 and so on,
/// stated at the ticks given.
fn placed(stated: &[Option<u64>]) -> Vec<i32> {
    let mut timeline = Timeline::default();
    let mut out = Vec::new();
    for (n, stated) in (1..).zip(stated) {
        let samples: Vec<i32> = [vec![n; 480], vec![-n; 480]].concat();
        let block = Block {
            sample_rate: 48_000,
            bits_per_sample: 16,
            channels: 2,
            len: 480,
            samples: &samples,
        };
        let flow = timeline.place(&Audio::Int(block), *stated, &mut |audio| {
            let Audio::Int(b) = audio else {
                panic!("not integers")
            };
            let (left, right) = b.samples.split_at(b.len);
            assert!(left.iter().zip(right).all(|(l, r)| *l == -*r));
            out.extend_from_slice(left);
            Ok(ControlFlow::Continue(()))
        });
        assert!(flow.unwrap().is_continue());
    }
    out
}

/// Runs of the same value: the value and how often.
fn runs(samples: &[i32]) -> Vec<(i32, usize)> {
    let mut runs: Vec<(i32, usize)> = Vec::new();
    for &s in samples {
        match runs.last_mut() {
            Some((value, count)) if *value == s => *count += 1,
            _ => runs.push((s, 1)),
        }
    }
    runs
}

#[test]
fn a_gap_is_filled_with_silence() {
    // The third block 200 ms after the second ends: 9,600 samples, more than one piece.
    let got = placed(&[Some(9000), None, Some(9000 + 1800 + 18_000), None]);
    assert_eq!(
        runs(&got),
        [(1, 480), (2, 480), (0, 9600), (3, 480), (4, 480)]
    );
}

#[test]
fn an_overlap_is_dropped() {
    // The third block starts 15 ms before the second ends: gone whole, with half the fourth.
    let got = placed(&[Some(9000), None, Some(9000 + 450), None, None]);
    assert_eq!(runs(&got), [(1, 480), (2, 480), (4, 240), (5, 480)]);
}

#[test]
fn jitter_within_the_tolerance_moves_nothing() {
    // 10 ms late, 10 ms early.
    let got = placed(&[Some(9000), Some(9000 + 1800), Some(9000 + 900), None]);
    assert_eq!(runs(&got), [(1, 480), (2, 480), (3, 480), (4, 480)]);
    // A tick more is a gap.
    let got = placed(&[Some(9000), Some(9000 + 1801)]);
    assert_eq!(runs(&got), [(1, 480), (0, 481), (2, 480)]);
}

#[test]
fn the_clocks_wrap_is_no_gap() {
    let got = placed(&[Some((1 << 33) - 450), Some(450), Some(1350)]);
    assert_eq!(runs(&got), [(1, 480), (2, 480), (3, 480)]);
}

#[test]
fn blocks_without_times_follow_on() {
    assert_eq!(runs(&placed(&[None, None])), [(1, 480), (2, 480)]);
}
