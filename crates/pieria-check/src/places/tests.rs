use super::*;

fn bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i / 9024 % 251) as u8).collect()
}

#[test]
fn a_stretch_reads_only_what_is_its_own() {
    let data: Vec<u8> = (0..100).collect();
    let part = Stretch::new(&data, 20, 30);
    assert_eq!(part.size(), Some(30));
    let mut buf = [0; 50];
    assert_eq!(part.read_at(0, &mut buf).unwrap(), 30);
    assert_eq!(buf[..30], data[20..50]);
    assert_eq!(part.read_at(25, &mut buf).unwrap(), 5);
    assert_eq!(part.read_at(30, &mut buf).unwrap(), 0);
    assert_eq!(part.read_at(u64::MAX, &mut buf).unwrap(), 0);
}

#[test]
fn the_ends_join_at_a_packets_start() {
    let data = bytes(9024 * 1100 + 77);
    let ends = Ends::of(&data).unwrap();
    let size = ends.size().unwrap();
    assert_eq!(size % 9024, 77);
    let mut all = Vec::new();
    let mut buf = vec![0; 100_000];
    loop {
        let n = ends.read_at(all.len() as u64, &mut buf).unwrap();
        if n == 0 {
            break;
        }
        all.extend_from_slice(&buf[..n]);
    }
    assert_eq!(all.len() as u64, size);
    let tail = all.len() - HEAD as usize;
    assert_eq!(all[..HEAD as usize], data[..HEAD as usize]);
    assert_eq!(all[HEAD as usize..], data[data.len() - tail..]);
    assert!(tail as u64 >= TAIL);
    // One too short to have a middle is read as it is.
    assert!(Ends::of(&bytes(9024 * 1000)).is_none());
}

fn places<'a>(clusters: &[(u64, u64)], duration_ms: u64, lines: Option<&'a Lines>) -> Places<'a> {
    Places {
        length_ms: 6000,
        shares: &SHARES,
        container: Container::Matroska,
        clock: Clock::lasting(duration_ms),
        size: Some(1_000_000_000),
        mkv: None,
        clusters: clusters.to_vec(),
        lines,
        tables: true,
        lost: None,
        lacks: None,
    }
}

#[test]
fn a_place_moves_to_where_lines_are_but_not_far() {
    // An hour, a cluster every five seconds.
    let clusters: Vec<(u64, u64)> = (0..720).map(|i| (i * 5000, i * 1_000_000 + 1)).collect();
    let plain = places(&clusters, 3_600_000, None);
    let time = |p: &Places<'_>, share| (p.cued(share).unwrap() - 1) / 1_000_000 * 5000;
    assert!(time(&plain, 0.5).abs_diff(1_800_000) <= 5000);
    assert_eq!(time(&plain, 0.0), 0);
    // Many lines three minutes before the middle less a little, and more far from it.
    let spoken = |at: u64| (0..3).map(move |i| at + i * 1500);
    let starts: Vec<u64> = spoken(300_000).chain(spoken(1_700_000)).collect();
    let lines = Lines::of(starts);
    let moved = places(&clusters, 3_600_000, Some(&lines));
    let at = time(&moved, 0.5);
    assert!(at <= 1_700_000 && at + 6400 >= 1_703_000, "{at}");
    // The end leaves room for a passage.
    assert!(time(&plain, 0.999) + 6400 <= 3_600_000);
}

#[test]
fn a_stretch_of_a_transport_stream_keeps_to_its_bytes() {
    let p = places(&[], 7_200_000, None);
    for (bytes, share) in [(u64::MAX, 0.5), (10_000_000, 0.9), (1, 0.05)] {
        let Way::Stretch(from, len, _) = p.stretch(40_000_000_000, 7_200_000, share, bytes).way
        else {
            panic!("a stretch");
        };
        assert_eq!(from % 9024, 0);
        assert!(len <= bytes && from + len <= 40_000_000_000);
        assert!(from.abs_diff((40e9 * share) as u64) < 9024);
    }
}
