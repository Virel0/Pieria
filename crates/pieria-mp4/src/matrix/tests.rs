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

/// A movie header with `values` as its matrix, of a file whose tracks last a second.
fn turned_mvhd(values: [i32; 9]) -> Vec<u8> {
    let mut header = mvhd(1000, 1000);
    // Its atom's 8 bytes, 4 of version and flags, the times, scale and duration, and 16 more.
    let at = 8 + 4 + 16 + 16;
    let matrix: Vec<u8> = values.iter().flat_map(|v| v.to_be_bytes()).collect();
    header[at..at + 36].copy_from_slice(&matrix);
    header
}

const UPRIGHT: [i32; 9] = [ONE, 0, 0, 0, ONE, 0, 0, 0, W];
const COUNTERCLOCKWISE: [i32; 9] = [0, -ONE, 0, ONE, 0, 0, 0, 0, W];

#[test]
fn the_movies_matrix_follows_each_tracks() {
    // ffprobe's answers for the same two matrices (docs/observations/display-matrix.md).
    let mirrored = [-ONE, 0, 0, 0, ONE, 0, 0, 0, W];
    for (track, movie, want) in [
        (UPRIGHT, UPRIGHT, None),
        (UPRIGHT, COUNTERCLOCKWISE, Some((90, false))),
        (COUNTERCLOCKWISE, COUNTERCLOCKWISE, Some((-180, false))),
        (mirrored, COUNTERCLOCKWISE, Some((-90, true))),
    ] {
        let traks = atom(b"trak", &tkhd(4, track));
        let moov = |parts: [Vec<u8>; 2]| [ftyp(), atom(b"moov", &parts.concat())].concat();
        // Whichever comes first.
        for data in [
            moov([turned_mvhd(movie), traks.clone()]),
            moov([traks, turned_mvhd(movie)]),
        ] {
            let found = displayed(data.as_slice(), &Limits::default()).unwrap();
            assert_eq!((found.len(), found[0].track), (1, 4));
            let got = found[0].orientation().map(|o| (o.rotation, o.mirrored));
            assert_eq!(got, want);
        }
    }
}

#[test]
fn reports_the_rotation_ffprobe_reports() {
    let of = |[a, b, c, d]: [i32; 4]| {
        let values = [a, b, 0, c, d, 0, 0, 0, W];
        let o = Matrix { track: 1, values }.orientation().unwrap();
        (o.rotation, o.mirrored)
    };
    assert_eq!(of([-ONE, 0, 0, -ONE]), (-180, false));
    assert_eq!(of([0, ONE, -ONE, 0]), (-90, false));
    // What -display_rotation 30 and -30 write: the fraction is left out.
    assert_eq!(of([56756, -32768, 32768, 56756]), (29, false));
    assert_eq!(of([56756, 32768, -32768, 56756]), (-29, false));
    // Scaled, whatever the scale.
    assert_eq!(of([0, -2 * ONE, ONE, 0]), (90, false));
    // Mirrored: left to right, then top to bottom.
    assert_eq!(of([-ONE, 0, 0, ONE]), (-180, true));
    assert_eq!(of([ONE, 0, 0, -ONE]), (0, true));
    // Nothing to go by.
    assert_eq!(of([0; 4]), (0, false));
    // Moved, though not turned, it's still a matrix to report.
    let moved = Matrix {
        track: 1,
        values: [ONE, 0, 0, 0, ONE, 0, 640, 0, W],
    };
    assert_eq!(moved.orientation().map(|o| o.rotation), Some(0));
}

#[test]
fn every_quarter_turn_makes_the_matrix_it_is_read_from() {
    for rotation in [0, 90, 180, -90] {
        for mirrored in [false, true] {
            let values = turning(f64::from(rotation), mirrored);
            let matrix = Matrix { track: 1, values };
            let want = Orientation { rotation, mirrored };
            assert_eq!(matrix.quarter_turn(), Some(want));
        }
    }
    assert_eq!(turning(90.0, false), COUNTERCLOCKWISE);
    let other = |values| Matrix { track: 1, values }.quarter_turn();
    assert_eq!(other(turning(45.0, true)), None);
    assert_eq!(other([0, -2 * ONE, 0, 2 * ONE, 0, 0, 0, 0, W]), None);
    assert_eq!(other([ONE, 0, 0, i32::MIN, ONE, 0, 0, 0, W]), None);
}

#[test]
fn a_damaged_atom_ends_the_search_for_matrices() {
    let mut data = file(&[
        atom(b"trak", &tkhd(1, COUNTERCLOCKWISE)),
        atom(b"trak", &tkhd(2, COUNTERCLOCKWISE)),
    ]);
    // The second track says it's longer than the movie.
    let at = data.windows(4).rposition(|w| w == b"trak").unwrap() - 4;
    data[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    let found = displayed(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(found.iter().map(|m| m.track).collect::<Vec<_>>(), [1]);
    assert_eq!(displayed(&ftyp()[..], &Limits::default()).unwrap(), []);
}
