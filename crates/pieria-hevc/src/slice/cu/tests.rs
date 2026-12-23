//! Partition modes against table 9-45 and table 7-10, with the arithmetic encoder writing the
//! bins: four prediction blocks in an inter coding unit among them, which no stream at hand
//! holds.

use pieria_headers::hevc::SliceType;

use super::*;
use crate::cabac::initial;
use crate::craft::{Encoder, Writer};

/// Codes `bins` (a context, or none for a bypass bin) and reads a `part_mode` back.
fn read(bins: &[(Option<usize>, bool)], intra: bool, least: bool, log2: u32, amp: bool) -> Part {
    let contexts = initial(SliceType::P, false, 30);
    let mut enc = Encoder::new(Writer::default(), contexts);
    for &(at, bin) in bins {
        match at {
            Some(at) => enc.decision(ctx::PART_MODE + at, bin),
            None => enc.bypass(bin),
        }
    }
    enc.terminate(true);
    let data = enc.out.bytes.clone();
    let mut cabac = Cabac::new(&data, contexts);
    let part = part_mode(&mut cabac, intra, least, log2, amp);
    // Nothing more was read than was written: the terminating bin comes next.
    assert!(cabac.terminate(), "{bins:?}");
    part
}

#[test]
fn part_mode_follows_table_9_45() {
    let (c, b) = (Some, None);
    // Intra: 1 and 0.
    assert_eq!(read(&[(c(0), true)], true, true, 3, false), Part::Whole);
    assert_eq!(read(&[(c(0), false)], true, true, 3, false), Part::Quarters);
    // The smallest coding block, 8x8: 1, 01, 00.
    assert_eq!(
        read(&[(c(0), false), (c(1), true)], false, true, 3, true),
        Part::Rows
    );
    assert_eq!(
        read(&[(c(0), false), (c(1), false)], false, true, 3, true),
        Part::Columns
    );
    // The smallest, larger than 8x8: 1, 01, 001, 000, the last four blocks.
    let nx2n = [(c(0), false), (c(1), false), (c(2), true)];
    let nxn = [(c(0), false), (c(1), false), (c(2), false)];
    assert_eq!(read(&nx2n, false, true, 4, true), Part::Columns);
    assert_eq!(read(&nxn, false, true, 4, true), Part::Quarters);
    assert_eq!(
        read(&[(c(0), false), (c(1), true)], false, true, 4, true),
        Part::Rows
    );
    // Larger than the smallest, without asymmetric partitions: 1, 01, 00.
    assert_eq!(
        read(&[(c(0), false), (c(1), true)], false, false, 4, false),
        Part::Rows
    );
    assert_eq!(
        read(&[(c(0), false), (c(1), false)], false, false, 4, false),
        Part::Columns
    );
    // With them: 011, 0100, 0101, 001, 0000, 0001, the fourth bin bypass.
    let amp = |rows: bool, third: bool, fourth: Option<bool>| {
        let mut bins = vec![(c(0), false), (c(1), rows), (c(3), third)];
        bins.extend(fourth.map(|f| (b, f)));
        read(&bins, false, false, 5, true)
    };
    assert_eq!(amp(true, true, None), Part::Rows);
    assert_eq!(amp(true, false, Some(false)), Part::Top);
    assert_eq!(amp(true, false, Some(true)), Part::Bottom);
    assert_eq!(amp(false, true, None), Part::Columns);
    assert_eq!(amp(false, false, Some(false)), Part::Left);
    assert_eq!(amp(false, false, Some(true)), Part::Right);
}

#[test]
fn prediction_blocks_follow_table_7_10() {
    let blocks = |p: Part, s| {
        let (b, n) = p.blocks(s);
        b[..n].to_vec()
    };
    assert_eq!(blocks(Part::Whole, 16), [[0, 0, 16, 16]]);
    assert_eq!(blocks(Part::Rows, 16), [[0, 0, 16, 8], [0, 8, 16, 8]]);
    assert_eq!(blocks(Part::Columns, 16), [[0, 0, 8, 16], [8, 0, 8, 16]]);
    let quarters = [[0, 0, 8, 8], [8, 0, 8, 8], [0, 8, 8, 8], [8, 8, 8, 8]];
    assert_eq!(blocks(Part::Quarters, 16), quarters);
    assert_eq!(blocks(Part::Top, 32), [[0, 0, 32, 8], [0, 8, 32, 24]]);
    assert_eq!(blocks(Part::Bottom, 32), [[0, 0, 32, 24], [0, 24, 32, 8]]);
    assert_eq!(blocks(Part::Left, 32), [[0, 0, 8, 32], [8, 0, 24, 32]]);
    assert_eq!(blocks(Part::Right, 32), [[0, 0, 24, 32], [24, 0, 8, 32]]);
    // Every partition covers its coding block once.
    for p in [
        Part::Rows,
        Part::Columns,
        Part::Quarters,
        Part::Top,
        Part::Bottom,
        Part::Left,
        Part::Right,
    ] {
        let area: usize = blocks(p, 64).iter().map(|b| b[2] * b[3]).sum();
        assert_eq!(area, 64 * 64, "{p:?}");
    }
}
