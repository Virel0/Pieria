use std::sync::{Condvar, Mutex};

use super::{AHEAD, Coder, Fail, Lane, Shared, Step};
use crate::ec::tokens::Tokens;
use crate::ec::{Sink, SymbolWriter};

/// Tiles of `rows` rows each, nothing found yet.
fn shared(rows: &[usize]) -> Shared {
    let lane = |&rows: &usize| Lane {
        ready: (0..rows).map(|_| None).collect(),
        coder: Some(Coder {
            writer: SymbolWriter::new(true, usize::MAX),
            cdfs: Vec::new(),
        }),
        ..Lane::default()
    };
    Shared {
        lanes: rows.iter().map(lane).collect(),
        failed: false,
    }
}

/// A row of `symbols` symbols.
fn row(symbols: usize) -> Tokens {
    let mut tokens = Tokens::default();
    for _ in 0..symbols {
        tokens.bool(true);
    }
    tokens
}

/// The row the next step finds.
fn find(shared: &mut Shared) -> (usize, usize) {
    match shared.step() {
        Step::Find(t, k) => (t, k),
        _ => panic!("no row to find"),
    }
}

#[test]
fn rows_are_found_in_turn_through_the_tiles() {
    let mut shared = shared(&[3, 1, 2]);
    let order: Vec<_> = (0..6).map(|_| find(&mut shared)).collect();
    assert_eq!(order, [(0, 0), (1, 0), (2, 0), (0, 1), (2, 1), (0, 2)]);
    // Every row is handed out and none found: there is only waiting.
    assert!(matches!(shared.step(), Step::Wait));
}

#[test]
fn a_row_ready_is_coded_before_another_is_found() {
    let mut shared = shared(&[2, 2]);
    assert_eq!((find(&mut shared), find(&mut shared)), ((0, 0), (1, 0)));
    shared.found(1, 0, row(5)).unwrap();
    let Step::Code(1, coder, tokens) = shared.step() else {
        panic!("tile 1's row isn't coded");
    };
    assert_eq!(tokens.len(), 5);
    // While its coder is out, the tile's next row waits, found or not; others go on.
    assert_eq!(find(&mut shared), (0, 1));
    assert_eq!(find(&mut shared), (1, 1));
    shared.found(1, 1, row(7)).unwrap();
    assert!(matches!(shared.step(), Step::Wait));
    shared.coded(1, coder, 5).unwrap();
    assert!(matches!(shared.step(), Step::Code(1, ..)));
}

#[test]
fn rows_are_coded_in_order() {
    let mut shared = shared(&[3]);
    for _ in 0..3 {
        find(&mut shared);
    }
    // The third row and the second are found before the first: nothing is coded yet.
    shared.found(0, 2, row(1)).unwrap();
    shared.found(0, 1, row(2)).unwrap();
    assert!(matches!(shared.step(), Step::Wait));
    shared.found(0, 0, row(3)).unwrap();
    for symbols in [3, 2, 1] {
        let Step::Code(0, coder, tokens) = shared.step() else {
            panic!("no row to code");
        };
        assert_eq!(tokens.len(), symbols);
        shared.coded(0, coder, symbols).unwrap();
    }
    assert!(matches!(shared.step(), Step::Stop));
}

#[test]
fn the_tile_with_the_most_symbols_left_is_coded_first() {
    let mut shared = shared(&[2, 4, 2]);
    for _ in 0..3 {
        find(&mut shared);
    }
    // Tile 1's first row is no longer than tile 2's, but three more rows like it follow.
    shared.found(0, 0, row(10)).unwrap();
    shared.found(1, 0, row(40)).unwrap();
    shared.found(2, 0, row(50)).unwrap();
    assert_eq!(
        shared.lanes.iter().map(Lane::left).collect::<Vec<_>>(),
        [20, 160, 100]
    );
    let order: Vec<usize> = (0..3)
        .map(|_| match shared.step() {
            Step::Code(t, ..) => t,
            _ => panic!("no row to code"),
        })
        .collect();
    assert_eq!(order, [1, 2, 0]);
}

#[test]
fn rows_are_found_no_further_ahead_than_the_coder_takes_them() {
    let mut shared = shared(&[AHEAD + 3]);
    for k in 0..AHEAD {
        assert_eq!(find(&mut shared), (0, k));
    }
    assert!(matches!(shared.step(), Step::Wait));
    // The coder takes the first row; no further row is found until it has coded it.
    shared.found(0, 0, row(1)).unwrap();
    let Step::Code(0, coder, _) = shared.step() else {
        panic!("no row to code");
    };
    assert!(matches!(shared.step(), Step::Wait));
    shared.coded(0, coder, 1).unwrap();
    assert_eq!(find(&mut shared), (0, AHEAD));
    assert!(matches!(shared.step(), Step::Wait));
}

#[test]
fn a_thread_that_stops_short_stops_the_others() {
    let shared = (Mutex::new(shared(&[2, 2])), Condvar::new());
    let finished = Fail {
        shared: &shared,
        finished: true,
    };
    drop(finished);
    assert!(matches!(shared.0.lock().unwrap().step(), Step::Find(0, 0)));
    let stopped = Fail {
        shared: &shared,
        finished: false,
    };
    drop(stopped);
    assert!(shared.0.lock().unwrap().failed);
    assert!(matches!(shared.0.lock().unwrap().step(), Step::Stop));
}
