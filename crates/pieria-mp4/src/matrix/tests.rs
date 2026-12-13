use super::*;
use crate::movie::tests::{ftyp, mvhd, trak};
use crate::testing::{atom, be, full};

const ONE: i32 = 0x1_0000;
const W: i32 = 0x4000_0000;

/// A version 0 track header with `values` as its matrix.
fn tkhd(id: u32, values: [i32; 9]) -> Vec<u8> {
    let matrix: Vec<u8> = values.iter().flat_map(|v| v.to_be_bytes()).collect();
    let body = be(&[
        &[0; 8],
        &id.to_be_bytes(),
        &[0; 4],
        &1000u32.to_be_bytes(),
        &[0; 8 + 2 + 2 + 2 + 2],
        &matrix,
        &[0; 8],
    ]);
    full(b"tkhd", 0, 3, &body)
}

fn file(traks: &[Vec<u8>]) -> Vec<u8> {
    [
        ftyp(),
        atom(b"moov", &[mvhd(1000, 1000), traks.concat()].concat()),
    ]
    .concat()
}

#[test]
fn reads_each_tracks_matrix_in_order() {
    let turned = [0, -ONE, 0, ONE, 0, 0, 0, 0, W];
    let data = file(&[
        atom(b"trak", &tkhd(1, [ONE, 0, 0, 0, ONE, 0, 0, 0, W])),
        atom(b"trak", &tkhd(7, turned)),
    ]);
    let found = matrices(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].track, found[0].rotation()), (1, Some(0)));
    assert_eq!(found[1].track, 7);
    assert_eq!(found[1].values, turned);
    assert_eq!(found[1].rotation(), Some(90));
}

#[test]
fn reads_the_matrix_after_a_long_header() {
    let matrix: Vec<u8> = [-ONE, 0, 0, 0, -ONE, 0, 0, 0, W]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect();
    let body = be(&[
        &[0; 16],
        &3u32.to_be_bytes(),
        &[0; 4],
        &1000u64.to_be_bytes(),
        &[0; 16],
        &matrix,
        &[0; 8],
    ]);
    let data = file(&[atom(b"trak", &full(b"tkhd", 1, 3, &body))]);
    let found = matrices(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!((found[0].track, found[0].rotation()), (3, Some(180)));
}

#[test]
fn names_quarter_turns_and_nothing_else() {
    let rotation = |values| Matrix { track: 1, values }.rotation();
    assert_eq!(rotation([0, ONE, 0, -ONE, 0, 0, 0, 0, W]), Some(-90));
    // Placed elsewhere, still upright.
    assert_eq!(rotation([ONE, 0, 0, 0, ONE, 0, 640, 0, W]), Some(0));
    // A mirror image, a scaling and a perspective aren't turns.
    assert_eq!(rotation([-ONE, 0, 0, 0, ONE, 0, 0, 0, W]), None);
    assert_eq!(rotation([2 * ONE, 0, 0, 0, 2 * ONE, 0, 0, 0, W]), None);
    assert_eq!(rotation([ONE, 0, 1, 0, ONE, 0, 0, 0, W]), None);
}

#[test]
fn leaves_out_a_track_whose_header_is_cut_short() {
    let data = file(&[atom(b"trak", &full(b"tkhd", 0, 3, &[0; 20])), trak(2)]);
    let found = matrices(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].track, 2);
}

#[test]
fn needs_a_movie() {
    let data = ftyp();
    assert!(matrices(data.as_slice(), &Limits::default()).is_err());
}
