use super::*;

/// The times and durations a block's frames are handed on with, in milliseconds.
fn place(laces: &mut Laces, frames: usize, block: Option<u64>) -> Vec<(i64, Option<u64>)> {
    let mut got = Vec::new();
    let mut each = |p: Packet| {
        got.push((p.pts, p.duration));
        Ok(ControlFlow::Continue(()))
    };
    for _ in 0..frames {
        assert!(
            laces
                .push((1000, block, true), vec![0], &mut each)
                .unwrap()
                .is_continue()
        );
    }
    assert!(laces.finish(&mut each).unwrap().is_continue());
    got
}

// AAC at 48 kHz: a DefaultDuration of 21,333,333 ns, in a file counting milliseconds. The times
// are those ffprobe lists for such blocks, laced with Xiph lacing.

#[test]
fn places_laced_frames_through_their_blocks_duration() {
    let mut laces = Laces::new(Some(21_333_333), 1_000_000);
    // BlockDuration 86 over 4 frames: 0, 21.5, 43, 64.5 ms, rounded down.
    assert_eq!(
        place(&mut laces, 4, Some(86)),
        [
            (1000, Some(21)),
            (1021, Some(22)),
            (1043, Some(21)),
            (1064, Some(22))
        ]
    );
    // BlockDuration 100 over 3 frames.
    let times: Vec<i64> = place(&mut laces, 3, Some(100))
        .iter()
        .map(|t| t.0)
        .collect();
    assert_eq!(times, [1000, 1033, 1066]);
}

#[test]
fn without_a_block_duration_8_frames_last_their_default_duration_added_up() {
    // 8 × 21.333 ms is 170 ms rounded down; ffprobe lists 0, 21, 42, 63, 85, 106, 127, 148.
    let mut laces = Laces::new(Some(21_333_333), 1_000_000);
    let got = place(&mut laces, 8, None);
    let times: Vec<i64> = got.iter().map(|t| t.0 - 1000).collect();
    assert_eq!(times, [0, 21, 42, 63, 85, 106, 127, 148]);
    assert_eq!(got[7].1, Some(22));
    // At 44.1 kHz, 23,219,955 ns: 185 ms for 8.
    let mut laces = Laces::new(Some(23_219_955), 1_000_000);
    let times: Vec<i64> = place(&mut laces, 8, None)
        .iter()
        .map(|t| t.0 - 1000)
        .collect();
    assert_eq!(times, [0, 23, 46, 69, 92, 115, 138, 161]);
}

#[test]
fn refuses_laced_frames_it_cant_place() {
    let mut laces = Laces::new(None, 1_000_000);
    let mut each = |_: Packet| Ok(ControlFlow::Continue(()));
    for _ in 0..2 {
        assert!(laces.push((0, None, true), vec![0], &mut each).is_ok());
    }
    assert!(laces.finish(&mut each).is_err());
    // A block of one frame needs nothing more.
    assert!(laces.push((0, None, true), vec![0], &mut each).is_ok());
    assert!(laces.finish(&mut each).is_ok());
}
