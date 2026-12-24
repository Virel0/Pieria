//! Merge candidates against 8.5.3.2.2 and 8.5.3.2.3 where no stream at hand tells a mistake:
//! the parallel merge level, the limit on B2, and the blocks too small for two vectors.

use pieria_core::Limits;
use pieria_headers::hevc::{parse_picture, parse_sequence, parse_slice_header};
use pieria_headers::nal::annex_b;

use super::*;
use crate::cabac::{CONTEXTS, Cabac};
use crate::craft::{Config, stream};
use crate::finished::Picture;
use crate::layout::Layout;
use crate::picture::Current;
use crate::scratch::Scratch;
use crate::slice::{Carried, Params, Refs};
use crate::tools::Tools;

/// One vector, from list 0.
fn one(x: i16) -> Motion {
    Motion {
        mv: [[x, 0], [0; 2]],
        ref_idx: [0, -1],
    }
}

/// A vector from each list.
fn two(x: i16) -> Motion {
    Motion {
        mv: [[x, 0], [x, 4]],
        ref_idx: [0, 0],
    }
}

/// Candidate `merge_idx` of `b` in a 64x64 coding tree block whose blocks at `around` have the
/// motion given, under `Log2ParMrgLevel` `level`, in a B slice if `b_slice`.
fn merged(
    b: Block,
    level: u32,
    b_slice: bool,
    around: &[([usize; 2], Motion)],
    merge_idx: usize,
) -> Motion {
    let limits = Limits::default();
    let bytes = stream(&Config {
        ctb_log2: 6,
        ..Config::default()
    });
    let units = annex_b(&bytes);
    let sps = parse_sequence(units[1], &limits).unwrap();
    let pps = parse_picture(units[2], &sps).unwrap();
    let sh = parse_slice_header(units[3], &sps, &pps, None, &limits).unwrap();
    assert!(!sh.slice_temporal_mvp_enabled);
    let lay = Layout::new(&sps, &pps, &limits).unwrap();
    let mut pic = Current::new(&lay, 8, &limits).unwrap();
    pic.ctb_slice.fill(0);
    for &([x, y], m) in around {
        *pic.motion.at(x >> 2, y >> 2).unwrap() = m;
    }
    let grey = std::sync::Arc::new(Picture::grey(&lay, 8, 0, &limits).unwrap());
    let refs = Refs {
        lists: [vec![grey.clone()], vec![grey]],
        ..Refs::default()
    };
    let mut d = SliceDecoder {
        sps: &sps,
        pps: &pps,
        sh: &sh,
        lay: &lay,
        refs: &refs,
        factors: None,
        poc: 1,
        p: Params {
            ctb_log2: 6,
            min_cb_log2: 3,
            min_tb_log2: 2,
            merge_level: level,
            max_merge: 5,
            b_slice,
            ..Params::default()
        },
        cabac: Cabac::new(&[], [0; CONTEXTS]),
        pic: &mut pic,
        carried: &mut Carried::default(),
        scratch: &mut Scratch::default(),
        tools: &mut Tools::default(),
        slice_index: 0,
        qp_y: 30,
        qp_pred: 30,
        delta_coded: false,
        cu_qp_delta: 0,
    };
    d.merge_motion(&b, merge_idx)
}

/// The 8x8 coding block at `cb`, whole.
fn whole(cb: [usize; 2]) -> Block {
    Block {
        cb,
        cb_size: 8,
        x: cb[0],
        y: cb[1],
        w: 8,
        h: 8,
        part_idx: 0,
        part: Part::Whole,
    }
}

#[test]
fn blocks_of_8x4_and_4x8_keep_one_vector() {
    let b = whole([32, 32]);
    // A1 is at (31, 39) for the whole block and for its right or lower half's left side.
    let around = [([31, 39], two(8)), ([31, 35], two(8)), ([35, 31], two(8))];
    assert_eq!(merged(b, 2, true, &around, 0), two(8));
    let flat = Block {
        h: 4,
        part: Part::Rows,
        ..b
    };
    let narrow = Block {
        w: 4,
        part: Part::Columns,
        ..b
    };
    for small in [flat, narrow] {
        assert_eq!(merged(small, 2, true, &around, 0), one(8));
    }
}

#[test]
fn an_8x8_blocks_parts_share_candidates_above_level_2() {
    // The right half of an 8x8 coding block: its A1 is the left half, which it may not merge
    // with, so B1 is first. Above level 2 it takes the whole block's candidates: A1 first.
    let right = Block {
        x: 36,
        w: 4,
        part_idx: 1,
        part: Part::Columns,
        ..whole([32, 32])
    };
    let around = [([31, 39], one(4)), ([39, 31], one(12))];
    assert_eq!(merged(right, 2, false, &around, 0), one(12));
    assert_eq!(merged(right, 3, false, &around, 0), one(4));
}

#[test]
fn neighbours_in_the_same_merge_region_are_left_out() {
    // A1 at (39, 39) shares the 16x16 region at (32, 32) with the block; B1 at (47, 31)
    // doesn't.
    let b = whole([40, 32]);
    let around = [([39, 39], one(4)), ([47, 31], one(12))];
    assert_eq!(merged(b, 3, false, &around, 0), one(4));
    assert_eq!(merged(b, 4, false, &around, 0), one(12));
}

#[test]
fn b2_is_only_a_candidate_when_another_is_missing() {
    let b = whole([32, 32]);
    // A1, B1, B0, A0 and B2, in that order.
    let around = [
        ([31, 39], one(4)),
        ([39, 31], one(8)),
        ([40, 31], one(12)),
        ([31, 40], one(16)),
        ([31, 31], one(20)),
    ];
    let list = |around: &[_]| [0, 1, 2, 3, 4].map(|i| merged(b, 2, false, around, i));
    assert_eq!(list(&around), [one(4), one(8), one(12), one(16), one(0)]);
    // A0 the same as A1 is left out, and B2 comes in.
    let mut fewer = around;
    fewer[3].1 = one(4);
    assert_eq!(list(&fewer), [one(4), one(8), one(12), one(20), one(0)]);
}
