use super::{MODES, WHOLE, nearest, predicted_whole};
use crate::forward::Forward;
use crate::frame::{FrameState, Grid, Node, TileRect};
use crate::plane::Plane;
use crate::predict::{Place, edges};
use crate::preset::Preset;
use crate::search::Search;
use crate::tables::{mode, tx_type};

/// A frame of one superblock at quantizer 120 whose luma sample at `x`, `y` is `luma(x, y)`,
/// with flat chroma.
fn frame(luma: impl Fn(usize, usize) -> u16) -> FrameState {
    let mut source = [
        Plane::new(64, 64, 0),
        Plane::new(32, 32, 128),
        Plane::new(32, 32, 128),
    ];
    for y in 0..64 {
        for (x, s) in source[0].row_mut(0, y, 64).iter_mut().enumerate() {
            *s = luma(x, y);
        }
    }
    FrameState {
        bit_depth: 8,
        qindex: 120,
        width: 64,
        height: 64,
        mi_cols: 16,
        mi_rows: 16,
        source,
        recon: [
            Plane::new(64, 64, 0),
            Plane::new(32, 32, 0),
            Plane::new(32, 32, 0),
        ],
        grid: Grid::new(16, 16),
    }
}

/// The superblock of `frame` as the fast key frame search decides it.
fn searched(frame: &FrameState) -> Node {
    let forward = Forward::new();
    let band = frame.band(TileRect::whole(16, 16), 0);
    Search::new(band, &forward, true, None)
        .with_effort(Preset::FASTEST.effort())
        .superblock(0, 0)
}

/// The blocks of `node`: each one's size, luma mode, chroma mode and transform type.
fn blocks(node: &Node, out: &mut Vec<(u32, u8, u8, u8)>) {
    match node {
        Node::Block(b) => out.push((b.bsl, b.y_mode, b.uv_mode, b.tx_type)),
        Node::Split(quarters) => quarters.iter().for_each(|q| blocks(q, out)),
        Node::Outside => {}
    }
}

/// Noise from a hash, 0 to 255.
fn noise(x: usize, y: usize) -> u16 {
    let h = (x as u32)
        .wrapping_mul(2_654_435_761)
        .wrapping_add((y as u32).wrapping_mul(2_246_822_519));
    ((h ^ (h >> 15)) & 255) as u16
}

#[test]
fn a_flat_superblock_is_four_whole_squares_and_noise_is_split_to_the_smallest() {
    let mut flat = Vec::new();
    // The middle value, which a block with no samples around it is predicted as: 64 × 64 is
    // always split, and each 32 × 32 quarter is predicted exactly and stays whole.
    blocks(&searched(&frame(|_, _| 128)), &mut flat);
    assert_eq!(flat.len(), 4);
    assert!(flat.iter().all(|b| b.0 == 3));
    let mut rough = Vec::new();
    blocks(&searched(&frame(noise)), &mut rough);
    assert_eq!(rough.len(), 64);
    assert!(rough.iter().all(|b| b.0 == 1));
}

#[test]
fn a_block_has_one_of_the_modes_tried_in_both_planes_and_the_dct() {
    for luma in [noise, |x, _| (x * 3) as u16, |_, y| (y * 3) as u16] {
        let mut found = Vec::new();
        blocks(&searched(&frame(luma)), &mut found);
        for (_, y_mode, uv_mode, kind) in found {
            assert!(MODES.contains(&y_mode));
            assert_eq!((uv_mode, kind), (y_mode, tx_type::DCT_DCT));
        }
    }
}

#[test]
fn columns_alike_are_predicted_from_above_and_rows_alike_from_the_left() {
    // Stripes the first row or column of blocks can't predict, having no samples there; the
    // blocks below and beside them repeat the reconstruction they are given.
    let mut down = Vec::new();
    blocks(&searched(&frame(|x, _| (x % 8 * 30) as u16)), &mut down);
    assert!(down.iter().any(|b| b.1 == mode::V));
    assert!(down.iter().all(|b| b.1 != mode::H));
    let mut across = Vec::new();
    blocks(&searched(&frame(|_, y| (y % 8 * 30) as u16)), &mut across);
    assert!(across.iter().any(|b| b.1 == mode::H));
    assert!(across.iter().all(|b| b.1 != mode::V));
}

#[test]
fn a_square_stays_whole_up_to_three_sixteenths_of_the_step_a_sample() {
    assert_eq!(WHOLE, (3, 16));
    // A 16 × 16 square at a step of 16: 256 · 16 · 3 / 16 = 768 is the last sum kept whole.
    assert!(predicted_whole(768, 256, 16));
    assert!(!predicted_whole(769, 256, 16));
    // A step that 16 doesn't divide: 1024 · 7 · 3 / 16 is 1344.
    assert!(predicted_whole(1344, 1024, 7));
    assert!(!predicted_whole(1345, 1024, 7));
    assert!(predicted_whole(0, 64, 1));
}

#[test]
fn the_nearest_mode_is_the_cheapest_on_a_tie_and_comes_with_its_prediction() {
    // An 8 × 8 block at 8, 8 of a plane whose sample is 5x: straight down predicts it
    // exactly, as nothing else tried does.
    let mut plane = Plane::new(64, 64, 0);
    for y in 0..64 {
        for (x, s) in plane.row_mut(0, y, 64).iter_mut().enumerate() {
            *s = (x * 5) as u16;
        }
    }
    let place = Place {
        x: 8,
        y: 8,
        log2: 3,
        left: true,
        above: true,
        above_right: false,
        below_left: false,
        max_x: 63,
        max_y: 63,
        bit_depth: 8,
    };
    let e = edges(&plane, &place);
    let source: Vec<i32> = (0..64).map(|i| (8 + i % 8) * 5).collect();
    let (m, sad, pred) = nearest(&e, &place, &source, 1.0);
    assert_eq!((m, sad), (mode::V, 0));
    assert_eq!(pred, source);
    // A flat block every mode predicts exactly goes to DC, guessed the fewest bits.
    let flat = edges(&Plane::new(64, 64, 77), &place);
    let (m, sad, pred) = nearest(&flat, &place, &[77; 64], 1.0);
    assert_eq!((m, sad), (mode::DC, 0));
    assert_eq!(pred, [77; 64]);
}
