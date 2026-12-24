//! Sample adaptive offset against 8.7.3.2, on a picture of one coding tree block and on two
//! slices the offsets may or may not cross.

use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::hevc::{Pcm, Pps, Sps, parse_picture, parse_sequence};

use super::*;
use crate::craft::{Config, parameter_sets};
use crate::finished::{Picture, Pool};
use crate::picture::{Sao, SliceInfo};

/// A picture of 32x16 samples in two 16x16 coding tree blocks, each a slice of its own.
fn setup() -> (Sps, Pps, Layout, Current) {
    let config = Config {
        size: [32, 16],
        sao: true,
        ..Config::default()
    };
    let sets = parameter_sets(&config);
    let limits = Limits::default();
    let sps = parse_sequence(&sets[1], &limits).unwrap();
    let pps = parse_picture(&sets[2], &sps).unwrap();
    let lay = Layout::new(&sps, &pps, &limits).unwrap();
    let mut pic = Current::new(&lay, 8, &limits).unwrap();
    pic.ctb_slice = vec![0, 1];
    let slice = SliceInfo {
        filter_across: true,
        ..SliceInfo::default()
    };
    pic.slices = vec![slice.clone(), slice];
    (sps, pps, lay, pic)
}

fn run(sps: &Sps, pps: &Pps, lay: &Layout, pic: &mut Current) {
    let out = Picture::new(lay, 8, 0, &Limits::default(), &Pool::default()).unwrap();
    pic.out = Some(Arc::new(out));
    SampleOffset { lay, sps, pps }.run(pic, 0..lay.height);
    // The tests look at the finished samples where they put the ones before.
    let out = pic.out.take().unwrap();
    for (c, plane) in pic.planes.iter_mut().enumerate() {
        let n = plane.width * plane.height;
        plane.samples.copy(0, out.view(c).samples, 0, n);
    }
}

#[test]
fn a_band_offset_moves_four_bands_of_values() {
    let (sps, pps, lay, mut pic) = setup();
    for x in 0..16 {
        for y in 0..16 {
            pic.planes[0].set(x, y, (x * 16 + y) as u16);
        }
    }
    // Bands of 8 values from band 30: 240..255 and, wrapping, 0..15.
    pic.sao[0] = Sao {
        kind: [1, 0, 0],
        band: [30, 0, 0],
        offsets: [[5, -6, 7, -8], [0; 4], [0; 4]],
        ..Sao::default()
    };
    run(&sps, &pps, &lay, &mut pic);
    let luma = &pic.planes[0];
    assert_eq!(luma.get(15, 0), 240 + 5);
    assert_eq!(luma.get(15, 8), 248 - 6);
    // Clipped at the top of the range.
    assert_eq!(luma.get(15, 7), 247 + 5);
    assert_eq!((luma.get(0, 0), luma.get(0, 5)), (7, 12));
    assert_eq!((luma.get(0, 8), luma.get(0, 15)), (0, 7));
    // Other bands, and the block without offsets, stay.
    assert_eq!((luma.get(1, 0), luma.get(14, 15)), (16, 239));
    assert_eq!(luma.get(20, 3), 128);
}

#[test]
fn an_edge_offset_follows_the_neighbours_along_its_class() {
    let (sps, pps, lay, mut pic) = setup();
    // Columns 100, 90, 100, 110, 100, ... in the first block: valleys, steps and peaks across.
    let column = |x: usize| [100u16, 90, 100, 110][x % 4];
    for x in 0..32 {
        for y in 0..16 {
            pic.planes[0].set(x, y, column(x));
        }
    }
    pic.sao[0] = Sao {
        kind: [2, 0, 0],
        class: [0, 0, 0],
        offsets: [[4, 1, -1, -4], [0; 4], [0; 4]],
        ..Sao::default()
    };
    run(&sps, &pps, &lay, &mut pic);
    let luma = &pic.planes[0];
    // A valley rises by the first offset, a peak falls by the last; a sample between a lower
    // and a higher neighbour is neither, and stays.
    assert_eq!(
        (luma.get(1, 4), luma.get(3, 4), luma.get(2, 4)),
        (94, 106, 100)
    );
    // The picture's first column has no left neighbour: it stays, as 8-411 isn't reached.
    assert_eq!(luma.get(0, 4), 100);
    // The last column of the block reads the next block's first, across the slices.
    assert_eq!(luma.get(15, 4), 106);
    // Vertically (class 1) the same picture is flat: nothing moves.
    let mut flat = setup().3;
    for x in 0..32 {
        for y in 0..16 {
            flat.planes[0].set(x, y, column(x));
        }
    }
    flat.sao[0] = Sao {
        kind: [2, 0, 0],
        class: [1, 0, 0],
        offsets: [[4, 1, -1, -4], [0; 4], [0; 4]],
        ..Sao::default()
    };
    run(&sps, &pps, &lay, &mut flat);
    assert_eq!(
        (flat.planes[0].get(1, 4), flat.planes[0].get(3, 4)),
        (90, 110)
    );
}

#[test]
fn the_later_slice_says_whether_offsets_cross_into_it() {
    let offsets = Sao {
        kind: [2, 0, 0],
        class: [0, 0, 0],
        offsets: [[4, 1, -1, -4], [0; 4], [0; 4]],
        ..Sao::default()
    };
    // Column 15 is a peak (110) against column 14 (100) and the next block's column 16 (100).
    let fill = |pic: &mut Current| {
        for x in 0..32 {
            for y in 0..16 {
                pic.planes[0].set(x, y, [100u16, 90, 100, 110][x % 4]);
            }
        }
    };
    // The second slice forbids crossing: the first block's last column and the second's first
    // stay, each needing a sample from the other side.
    let (sps, pps, lay, mut pic) = setup();
    fill(&mut pic);
    pic.slices[1].filter_across = false;
    pic.sao = vec![offsets, offsets];
    run(&sps, &pps, &lay, &mut pic);
    assert_eq!(
        (pic.planes[0].get(15, 4), pic.planes[0].get(17, 4)),
        (110, 94)
    );
    // The first slice's flag doesn't matter between the two: the later slice decides.
    let (sps, pps, lay, mut pic) = setup();
    fill(&mut pic);
    pic.slices[0].filter_across = false;
    pic.sao = vec![offsets, offsets];
    run(&sps, &pps, &lay, &mut pic);
    assert_eq!(pic.planes[0].get(15, 4), 106);
    // A block no slice decoded gives no neighbours.
    let (sps, pps, lay, mut pic) = setup();
    fill(&mut pic);
    pic.ctb_slice[1] = NO_SLICE;
    pic.sao[0] = offsets;
    run(&sps, &pps, &lay, &mut pic);
    assert_eq!(pic.planes[0].get(15, 4), 110);
}

#[test]
fn the_later_of_two_slices_is_the_later_in_tile_order() {
    // Two tiles side by side, each a slice of two blocks: the second tile's upper block comes
    // after the first tile's lower one, though its address is smaller.
    let config = Config {
        size: [32, 32],
        columns: vec![1, 1],
        rows: vec![2],
        sao: true,
        ..Config::default()
    };
    let sets = parameter_sets(&config);
    let limits = Limits::default();
    let sps = parse_sequence(&sets[1], &limits).unwrap();
    let pps = parse_picture(&sets[2], &sps).unwrap();
    let lay = Layout::new(&sps, &pps, &limits).unwrap();
    assert_eq!(lay.rs_to_ts, [0, 2, 1, 3]);
    for (first, second) in [(true, false), (false, true)] {
        let mut pic = Current::new(&lay, 8, &limits).unwrap();
        pic.ctb_slice = vec![0, 1, 0, 1];
        pic.slices = [first, second]
            .map(|filter_across| SliceInfo {
                filter_across,
                ..SliceInfo::default()
            })
            .to_vec();
        // The lower left block's upper right sample, a peak along the rising diagonal, whose
        // upper neighbour is in the upper right block.
        pic.planes[0].set(15, 16, 140);
        pic.sao[2] = Sao {
            kind: [2, 0, 0],
            class: [3, 0, 0],
            offsets: [[4, 1, -1, -4], [0; 4], [0; 4]],
            ..Sao::default()
        };
        run(&sps, &pps, &lay, &mut pic);
        let want = if second { 136 } else { 140 };
        assert_eq!(pic.planes[0].get(15, 16), want, "{first} {second}");
    }
}

#[test]
fn neighbours_follow_table_8_13() {
    assert_eq!(NEIGHBOURS[0], [[-1, 0], [1, 0]]);
    assert_eq!(NEIGHBOURS[1], [[0, -1], [0, 1]]);
    assert_eq!(NEIGHBOURS[2], [[-1, -1], [1, 1]]);
    assert_eq!(NEIGHBOURS[3], [[1, -1], [-1, 1]]);
}

#[test]
fn samples_the_filters_must_leave_alone_stay_and_still_serve_as_neighbours() {
    // 8.7.3.2: a PCM coding unit's samples stay where its loop filter is off; the samples
    // beside it are offset as ever, compared with its samples.
    let (mut sps, pps, lay, mut pic) = setup();
    sps.pcm = Some(Pcm {
        pcm_sample_bit_depth_luma_minus1: 7,
        pcm_sample_bit_depth_chroma_minus1: 7,
        log2_min_pcm_luma_coding_block_size_minus3: 0,
        log2_diff_max_min_pcm_luma_coding_block_size: 0,
        pcm_loop_filter_disabled: true,
    });
    for x in 0..32 {
        for y in 0..16 {
            pic.planes[0].set(x, y, [100u16, 90, 100, 110][x % 4]);
        }
    }
    // The unfiltered unit: columns 4 to 7 of the first four rows.
    pic.cells.at(1, 0).unwrap().flags |= Cell::UNFILTERED;
    for kind in [1, 2] {
        pic.sao[0] = Sao {
            kind: [kind, 0, 0],
            // Values 88 to 119, every one the picture holds.
            band: [11, 0, 0],
            offsets: [[4, 4, 4, 4], [0; 4], [0; 4]],
            ..Sao::default()
        };
        let before = pic.planes[0].clone();
        run(&sps, &pps, &lay, &mut pic);
        let luma = &pic.planes[0];
        for x in 4..8 {
            assert_eq!(luma.get(x, 1), before.get(x, 1), "kind {kind}, column {x}");
        }
        // Column 3, a peak against column 4 inside the unit; column 5 in the row below it.
        assert_eq!(luma.get(3, 1), before.get(3, 1) + 4, "kind {kind}");
        assert_eq!(luma.get(5, 4), before.get(5, 4) + 4, "kind {kind}");
    }
}
