use super::*;

const PLAIN: Framing = Framing {
    size: PACKET,
    prefix: 0,
};
const PREFIXED: Framing = Framing {
    size: PACKET + 4,
    prefix: 4,
};

/// `count` packets, each of the stream its number names, whose other bytes are no sync byte.
fn packets(framing: Framing, count: usize) -> Vec<u8> {
    let one = |n: usize| {
        let mut p = vec![0xAA; framing.size];
        let head = [SYNC, (n >> 8) as u8 & 0x1F, n as u8, 0x10];
        p[framing.prefix..framing.prefix + 4].copy_from_slice(&head);
        // A stream's number may look like a sync byte.
        if head[2] == SYNC {
            p[framing.prefix + 2] = 0;
        }
        p
    };
    (0..count).flat_map(one).collect()
}

/// Where the packets a walk over `file` from `from` to `to` finds start, reading `stretches` at
/// once.
fn found(file: &[u8], framing: Framing, stretches: usize, from: u64, to: u64) -> Vec<u64> {
    let mut out = Vec::new();
    walk_by(file, (framing, stretches), from, to, |_, at| {
        out.push(at);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// `file` with bytes added, lost and changed in many places, drawn from `seed`.
fn damaged(mut file: Vec<u8>, size: usize, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761) | 1;
    let mut draw = |below: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % below
    };
    for _ in 0..12 {
        let at = draw(file.len() - 2 * size);
        let some = 1 + draw(2 * size - 1);
        match draw(4) {
            0 => drop(file.splice(at..at, std::iter::repeat_n(0xAA, some))),
            1 => drop(file.drain(at..at + some)),
            2 => file[at..at + some].fill(SYNC),
            _ => file[at / size * size..][..some].fill(0),
        }
    }
    file
}

#[test]
fn a_whole_files_packets_lie_at_multiples_of_their_length() {
    for framing in [PLAIN, PREFIXED] {
        let size = framing.size as u64;
        // Ends on a stretch, near one, and part way through a packet.
        for (count, extra) in [(3, 0), (32, 0), (33, 7), (35, 0), (600, 100)] {
            let mut file = packets(framing, count);
            file.extend(std::iter::repeat_n(SYNC, extra));
            let want: Vec<u64> = (0..count as u64).map(|n| n * size).collect();
            for stretches in [1, MANY] {
                assert_eq!(found(&file, framing, stretches, 0, u64::MAX), want);
            }
            // From within a packet, and up to the start of another.
            let some = found(&file, framing, 1, size + 5, 3 * size);
            assert_eq!(some, [size, 2 * size]);
        }
    }
}

#[test]
fn finds_the_packets_again_where_bytes_were_added_or_lost() {
    for framing in [PLAIN, PREFIXED] {
        let size = framing.size;
        let whole = packets(framing, 700);
        // Within a stretch, across the end of one, and across what is read at once.
        for at in [50 * size + 9, 64 * size - 90, 64 * size, 512 * size - 1] {
            for by in [1, 100, size - 1, 3 * size + 50] {
                let (before, after) = whole.split_at(at);
                let added = [before, &vec![0xAA; by], after].concat();
                let lost = [before, &after[by..]].concat();
                for (file, shift) in [(added, by as i64), (lost, -(by as i64))] {
                    let got = found(&file, framing, MANY, 0, u64::MAX);
                    // All but the packets the damage is in, and none from anywhere else.
                    let gone = by / size + 2;
                    assert!(got.len() >= 700 - gone, "{at} {shift}: {}", got.len());
                    for place in got {
                        let place = place as i64;
                        let on = |p: i64| p % size as i64 == 0;
                        assert!(on(place) || on(place - shift), "{at} {shift}: {place}");
                    }
                }
            }
        }
    }
}

#[test]
fn packets_that_lost_their_sync_byte_are_stepped_over_one_by_one() {
    let mut file = packets(PLAIN, 100);
    // One alone, two in a row, and every other one from a stretch's start on.
    let bad = [5, 20, 21, 64, 66, 68, 70, 98];
    for n in bad {
        file[n * PACKET] = 0;
    }
    let got = found(&file, PLAIN, 1, 0, u64::MAX);
    let kept = (0..100).filter(|n| !bad.contains(n));
    let want: Vec<u64> = kept.map(|n| (n * PACKET) as u64).collect();
    assert_eq!(got, want);
}

#[test]
fn a_walk_from_anywhere_comes_to_the_packets_the_whole_one_does() {
    for seed in 0..60 {
        let framing = [PLAIN, PREFIXED][seed as usize % 2];
        let size = framing.size;
        let file = damaged(packets(framing, 200), size, seed);
        let whole = found(&file, framing, MANY, 0, u64::MAX);
        assert_eq!(found(&file, framing, 1, 0, u64::MAX), whole, "seed {seed}");
        assert!(whole.is_sorted_by(|a, b| a < b));
        for from in (0..file.len()).step_by(131) {
            let later = found(&file, framing, 1, from as u64, u64::MAX);
            assert!(whole.ends_with(&later), "seed {seed}, from {from}");
            let after = whole.iter().filter(|&&at| at >= from as u64).count();
            assert!((after..=after + 1).contains(&later.len()), "seed {seed}");
        }
        // From a packet found, that one comes first.
        for &at in whole.iter().step_by(7) {
            assert_eq!(found(&file, framing, 1, at, at + 1), [at], "seed {seed}");
        }
    }
}

#[test]
fn bytes_that_never_come_back_into_step_end_the_walk() {
    let mut file = packets(PLAIN, 600);
    let kept = file.len() as u64;
    file.extend(std::iter::repeat_n(0xAA, 300_000));
    let got = found(&file, PLAIN, MANY, 0, u64::MAX);
    assert_eq!(got.len(), 600);
    assert!(got.iter().all(|&at| at < kept));
}
