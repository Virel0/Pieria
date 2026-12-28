use super::*;
use crate::testing::{el, master, text, uint as u};

fn block(track: u8, after: u8) -> Vec<u8> {
    el(
        ids::SIMPLE_BLOCK,
        &[&[0x80 | track, 0, after, 0x80][..], &[7; 100]].concat(),
    )
}

/// A cluster at 10 with a block of track 1, one of track 2, and `extra` between them.
fn cluster(extra: &[u8]) -> Vec<u8> {
    let time = u(ids::CLUSTER_TIMESTAMP, 10);
    master(
        ids::CLUSTER,
        &[time, block(1, 0), extra.to_vec(), block(2, 5)],
    )
}

/// A file with one track and `after` following it in its segment.
fn file(after: &[Vec<u8>]) -> Vec<u8> {
    let track = [
        u(ids::TRACK_NUMBER, 1),
        u(ids::TRACK_TYPE, 1),
        text(ids::CODEC_ID, "V_VP9"),
    ];
    let mut children = vec![
        master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]),
        master(ids::TRACKS, &[master(ids::TRACK_ENTRY, &track)]),
    ];
    children.extend_from_slice(after);
    let head = master(ids::EBML, &[text(ids::DOC_TYPE, "webm")]);
    [head, master(ids::SEGMENT, &children)].concat()
}

fn spans(file: &[u8]) -> Vec<Span> {
    let mkv = crate::read(file, &Limits::default()).unwrap();
    let mut out: Vec<Span> = Vec::new();
    each_span(file, &mkv, None, &Limits::default(), |s| {
        assert!(s.at < s.end && s.end <= file.len() as u64, "{s:?}");
        assert!(out.last().is_none_or(|l| l.end <= s.at), "{s:?}");
        out.push(s);
        ControlFlow::Continue(())
    })
    .unwrap();
    out
}

/// The spans other than elements, by their lengths.
fn odd(file: &[u8]) -> Vec<(u64, Holds)> {
    let mut spans = spans(file);
    spans.retain(|s| s.holds != Holds::Element);
    spans.iter().map(|s| (s.end - s.at, s.holds)).collect()
}

const ONE: Holds = Holds::Block {
    track: 1,
    timestamp: 10,
    duration: None,
};
const TWO: Holds = Holds::Block {
    track: 2,
    timestamp: 15,
    duration: None,
};

#[test]
fn every_byte_of_a_whole_file_is_accounted_for() {
    let void = el(ids::VOID, &[0; 50]);
    let file = file(&[void, cluster(&[]), cluster(&[])]);
    let spans = spans(&file);
    assert_eq!(spans.last().unwrap().end, file.len() as u64);
    assert!(spans.windows(2).all(|w| w[0].end == w[1].at));
    let block = |b| (113, b);
    let data_at = spans.iter().find(|s| s.end - s.at == 59).unwrap().at + 9;
    let want = [
        (59, Holds::Padding { data_at }),
        block(ONE),
        block(TWO),
        block(ONE),
        block(TWO),
    ];
    assert_eq!(odd(&file), want);
}

#[test]
fn elements_no_one_knows_are_told_from_bytes_that_are_none() {
    // 0x42 00 is an ID nothing has.
    let unknown = el(0x4200, &[1; 40]);
    let file_in = file(&[cluster(&unknown), unknown.clone(), cluster(&[])]);
    let found = odd(&file_in);
    assert_eq!(found[1], (50, Holds::Unknown), "in a cluster");
    assert_eq!(found[3], (50, Holds::Unknown), "between two");
    assert_eq!(found.len(), 6);

    let junk = vec![0; 3000];
    let found = odd(&file(&[cluster(&[]), junk.clone(), cluster(&[])]));
    assert_eq!(found[2], (3000, Holds::Lost));
    assert_eq!(found.len(), 5);
    // In a cluster they take its later blocks with them.
    let found = odd(&file(&[cluster(&junk), cluster(&[])]));
    assert_eq!(
        found,
        [(113, ONE), (3113, Holds::Lost), (113, ONE), (113, TWO)]
    );
}

#[test]
fn a_file_cut_short_ends_with_its_last_whole_block() {
    let whole = file(&[cluster(&[]), cluster(&[])]);
    let found = odd(&whole[..whole.len() - 1]);
    assert_eq!(found, [(113, ONE), (113, TWO), (113, ONE)]);
}

#[test]
fn a_cluster_may_be_started_from_and_the_walk_stopped() {
    let whole = file(&[cluster(&[]), cluster(&[])]);
    let mkv = crate::read(&whole[..], &Limits::default()).unwrap();
    let from = (whole.len() - cluster(&[]).len()) as u64;
    let mut n = 0;
    each_span(&whole[..], &mkv, Some(from), &Limits::default(), |s| {
        n += 1;
        assert!(s.at >= from);
        if n == 3 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .unwrap();
    assert_eq!(n, 3);
    let tight = Limits {
        max_elements: 4,
        ..Limits::default()
    };
    let all = |_| ControlFlow::Continue(());
    assert!(each_span(&whole[..], &mkv, None, &tight, all).is_err());
}
