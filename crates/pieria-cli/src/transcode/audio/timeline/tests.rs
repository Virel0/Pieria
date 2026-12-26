use super::*;

/// What comes out of blocks of 480 samples at 48 kHz, 10 ms each, holding 1, 2, 3 and so on,
/// stated at the ticks given.
fn placed(stated: &[Option<u64>]) -> Vec<i32> {
    let mut timeline = Timeline::default();
    let mut out = Vec::new();
    let first = stated.iter().flatten().next().copied().unwrap_or(0);
    for (n, stated) in (1..).zip(stated) {
        let samples: Vec<i32> = [vec![n; 480], vec![-n; 480]].concat();
        let block = Block {
            sample_rate: 48_000,
            bits_per_sample: 16,
            channels: 2,
            len: 480,
            samples: &samples,
        };
        let timed = stated.map(|pts| Timed::by_pts(pts, first, 48_000));
        let flow = timeline.place(&Audio::Int(block), timed, &mut |audio| {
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

/// What comes out of `timeline` for blocks of 480 samples, `n` holding the value `n`, placed
/// `at` milliseconds.
fn fed(
    timeline: &mut Timeline,
    blocks: &[(i32, Option<f64>)],
) -> Result<Vec<(i32, usize)>, Failure> {
    let mut out = Vec::new();
    let mut each = |audio: &Audio<'_>| {
        let Audio::Int(b) = audio else {
            panic!("not integers")
        };
        out.extend_from_slice(b.samples);
        Ok(ControlFlow::Continue(()))
    };
    for &(n, at) in blocks {
        let samples = vec![n; 480];
        let block = Audio::Int(Block {
            sample_rate: 48_000,
            bits_per_sample: 16,
            channels: 1,
            len: 480,
            samples: &samples,
        });
        let timed = at.map(|ms| Timed {
            at: ms * 48.0,
            within: 48.0,
            frames_from: None,
        });
        let _ = timeline.place(&block, timed, &mut each)?;
    }
    let _ = timeline.finish(&mut each)?;
    Ok(runs(&out))
}

#[test]
fn one_wrong_time_moves_nothing() {
    // A minute ahead, and a minute back; 5 blocks later the times are right again, or none is.
    for wrong in [60_000.0, -60_000.0] {
        let plain: Vec<(i32, usize)> = (1..=8).map(|n| (n, 480)).collect();
        for right in [Some(60.0), None] {
            let mut blocks: Vec<(i32, Option<f64>)> = (1..=8).map(|n| (n, None)).collect();
            blocks[0].1 = Some(0.0);
            blocks[2].1 = Some(wrong);
            blocks[6].1 = right;
            let got = fed(&mut Timeline::default(), &blocks).unwrap();
            assert_eq!(got, plain, "{wrong} ms, then {right:?}");
        }
    }
}

#[test]
fn a_long_gap_the_next_time_bears_out_is_filled() {
    let blocks = [
        (1, Some(0.0)),
        (2, Some(2010.0)),
        (3, None),
        (4, Some(2030.0)),
    ];
    let filled = [(1, 480), (0, 96_000), (2, 480), (3, 480), (4, 480)];
    assert_eq!(fed(&mut Timeline::default(), &blocks).unwrap(), filled);
    // Two wrong times that don't agree aren't believed.
    let blocks = [
        (1, Some(0.0)),
        (2, Some(2010.0)),
        (3, Some(9000.0)),
        (4, Some(30.0)),
    ];
    let plain = [(1, 480), (2, 480), (3, 480), (4, 480)];
    assert_eq!(fed(&mut Timeline::default(), &blocks).unwrap(), plain);
}

#[test]
fn a_time_that_comes_too_late_to_wait_for_still_bears_the_last_out() {
    // 1.2 s of blocks between the two.
    let mut blocks: Vec<(i32, Option<f64>)> = (1..=122).map(|n| (n, None)).collect();
    blocks[0].1 = Some(0.0);
    blocks[1].1 = Some(3010.0);
    blocks[121].1 = Some(4210.0);
    let got = fed(&mut Timeline::default(), &blocks).unwrap();
    let mut wanted: Vec<(i32, usize)> = (1..=121).map(|n| (n, 480)).collect();
    wanted.extend([(0, 144_000), (122, 480)]);
    assert_eq!(got, wanted);
}

#[test]
fn no_silence_is_made_past_the_videos_end() {
    let blocks = [(1, Some(0.0)), (2, Some(5010.0)), (3, Some(5020.0))];
    let mut timeline = Timeline::until(Some(5_000_000_000));
    let plain = [(1, 480), (2, 480), (3, 480)];
    assert_eq!(fed(&mut timeline, &blocks).unwrap(), plain);
    let mut timeline = Timeline::until(Some(5_020_000_000));
    let got = fed(&mut timeline, &blocks).unwrap();
    assert_eq!(got, [(1, 480), (0, 240_000), (2, 480), (3, 480)]);
    // Nor by many short steps.
    let blocks: Vec<(i32, Option<f64>)> =
        (1..=100).map(|n| (n, Some(400.0 * f64::from(n)))).collect();
    let got = fed(&mut Timeline::until(Some(2_000_000_000)), &blocks).unwrap();
    let silence: usize = got.iter().filter(|r| r.0 == 0).map(|r| r.1).sum();
    assert!(silence <= 96_000, "{silence}");
}

#[test]
fn times_twice_well_behind_are_refused_with_status_4() {
    let mut blocks: Vec<(i32, Option<f64>)> = (1..=300)
        .map(|n| (n, Some(10.0 * f64::from(n - 1))))
        .collect();
    blocks.extend([(301, Some(500.0)), (302, Some(510.0))]);
    let refused = fed(&mut Timeline::default(), &blocks).unwrap_err();
    assert_eq!(refused.code, 4, "{}", refused.message);
}

/// A stream's blocks: `every` samples each, some lost, `lost` picking how many before each; the
/// times are in whole milliseconds.
fn holed(every: i64, count: i64, lost: &mut dyn FnMut(i64) -> f64) -> Vec<Timed> {
    let mut at = 0.0;
    (0..count)
        .map(|n| {
            at += lost(n);
            let timed = Timed {
                at: (at / 48.0_f64).round() * 48.0,
                within: 48.0,
                frames_from: Some(0.0),
            };
            at += every as f64;
            timed
        })
        .collect()
}

/// Where each block of `every` samples lands in a run of them from the start, and in one from
/// block `from` on: nothing where the times don't tell its place.
fn places(every: i64, timed: &[Timed], from: Option<usize>) -> Vec<(usize, i64)> {
    let mut timeline = Timeline::default();
    let mut found = from.is_none();
    let mut places = Vec::new();
    for (n, &timed) in timed.iter().enumerate().skip(from.unwrap_or(0)) {
        let samples = vec![n as i32 + 1; every as usize];
        let block = Audio::Int(Block {
            sample_rate: 48_000,
            bits_per_sample: 16,
            channels: 1,
            len: samples.len(),
            samples: &samples,
        });
        let mut handed = Vec::new();
        let mut each = |audio: &Audio<'_>| {
            let Audio::Int(b) = audio else {
                panic!("not integers")
            };
            handed.push((b.samples[0], b.len as i64));
            Ok(ControlFlow::Continue(()))
        };
        if found {
            let _ = timeline.place(&block, Some(timed), &mut each).unwrap();
        } else {
            match timeline.find(&block, Some(timed)) {
                Found::At(_) => {
                    found = true;
                    let _ = timeline.hand_on(&block, &mut each).unwrap();
                }
                Found::NotYet => continue,
                Found::Never => return Vec::new(),
            }
        }
        // Counted back from where the sound now ends.
        let mut end = timeline.out;
        for &(value, len) in handed.iter().rev() {
            end -= len;
            if value != 0 {
                places.push((value as usize - 1, end));
            }
        }
    }
    places.sort_unstable();
    places
}

#[test]
fn a_decode_from_midway_finds_the_full_runs_places() {
    for every in [40, 240, 512, 1152, 1536, 4096] {
        // Whole frames lost, a second's worth in every 7, or half a frame and more.
        let second = 48_000 / every;
        let count = 20 * second;
        let whole = |n: i64| match n % (7 * second) {
            0 if n > 0 => (second * every) as f64,
            _ => 0.0,
        };
        let part = |n: i64| {
            if n == 3 * second {
                every as f64 * 70.5
            } else {
                0.0
            }
        };
        for (kind, lost) in [("whole", &whole as &dyn Fn(i64) -> f64), ("part", &part)] {
            let timed = holed(every, count, &mut |n| lost(n));
            let full = places(every, &timed, None);
            assert_eq!(full.len() as i64, count, "{every}, {kind}");
            let mut found = 0;
            for from in (0..count - 2 * second).step_by(second as usize / 3 + 1) {
                let later = places(every, &timed, Some(from as usize));
                assert!(full.ends_with(&later), "{every}, {kind}, from {from}");
                // Within three quarters of a second.
                found += usize::from(later.len() as i64 >= count - from - second * 3 / 4 - 1);
            }
            let least = if kind == "whole" { 40 } else { 0 };
            assert!(found >= least, "{every}, {kind}: found {found}");
        }
    }
}

#[test]
fn a_gap_of_whole_frames_loses_or_adds_no_sample() {
    for every in [512, 1536, 4096] {
        let timed = holed(every, 400, &mut |n| {
            if n == 100 { 50.0 * every as f64 } else { 0.0 }
        });
        for (n, at) in places(every, &timed, None) {
            let lost = if n >= 100 { 50 } else { 0 };
            assert_eq!(at, (n as i64 + lost) * every, "block {n} of {every}");
        }
    }
}

#[test]
fn a_time_exact_to_the_sample_places_a_block_of_any_length() {
    // AVI's PCM, cut a picture's worth at a time: 1,601 and 1,602 samples by turns.
    for at in [48_000, 49_601] {
        let mut timeline = Timeline::default();
        let samples = vec![0; 1602];
        let mut found = Vec::new();
        for (len, at) in [(1601, at), (1602, at + 1601)] {
            let block = Block {
                sample_rate: 48_000,
                bits_per_sample: 16,
                channels: 1,
                len,
                samples: &samples[..len],
            };
            let timed = Timed {
                at: at as f64,
                within: 0.0,
                frames_from: Some(0.0),
            };
            found.push(timeline.find(&Audio::Int(block), Some(timed)));
        }
        assert_eq!(found, [Found::At(at), Found::At(at + 1601)]);
    }
}
