//! Pictures tagged by their place in output order ([`Stream::tag_by_place`]).

use super::*;

/// Pushes `units`, each tagged with its number, then ends the stream; gives the tag each
/// picture put out reports, in order.
fn placed(units: &[Vec<u8>]) -> Vec<Option<u64>> {
    let mut stream = Stream::new(&Limits::default());
    stream.tag_by_place();
    let mut steps = Vec::new();
    for (i, u) in units.iter().enumerate() {
        stream.set_tag(Some(i as u64));
        stream.push(u, &mut steps).unwrap();
    }
    stream.finish(&mut steps).unwrap();
    did(&steps)
        .into_iter()
        .filter_map(|d| match d {
            Did::Output(_, _, tag) => Some(tag),
            Did::Decode(..) => None,
        })
        .collect()
}

fn tags(of: &[u64]) -> Vec<Option<u64>> {
    of.iter().map(|&t| Some(t)).collect()
}

#[test]
fn each_picture_reports_the_frame_at_its_place() {
    // Decoded I P B B P (units 2 to 6), put out I B B P P: by their own frames' tags that is
    // 2 4 5 3 6; by place, the frames in decoding order.
    let units = [
        sequence(false),
        entry(false, None),
        frame(PictureType::I).0,
        frame(PictureType::P).0,
        frame(PictureType::B).0,
        frame(PictureType::B).0,
        frame(PictureType::P).0,
    ];
    assert_eq!(placed(&units), tags(&[2, 3, 4, 5, 6]));
}

#[test]
fn frames_no_picture_comes_of_keep_their_places() {
    // Reading from a later I picture: the two B pictures after it are shown before it and
    // lack their earlier anchor, so they're skipped. The I picture stands third, where the
    // second B picture was decoded; the pictures after it follow from there.
    let units = [
        sequence(false),
        entry(false, None),
        frame(PictureType::I).0,
        frame(PictureType::B).0,
        frame(PictureType::B).0,
        frame(PictureType::P).0,
        frame(PictureType::B).0,
        frame(PictureType::P).0,
    ];
    // Put out: I (unit 2) at place 4, B (unit 6) at place 5, P (unit 5) at 6, P (unit 7) at 7.
    assert_eq!(placed(&units), tags(&[4, 5, 6, 7]));
}

#[test]
fn a_skipped_picture_and_the_last_anchor_take_their_places() {
    let units = [
        sequence(false),
        entry(false, None),
        frame(PictureType::I).0,
        frame(PictureType::Skipped).0,
        frame(PictureType::P).0,
    ];
    // Without B pictures every picture stands where it was decoded, the last one included.
    assert_eq!(placed(&units), tags(&[2, 3, 4]));
}

#[test]
fn simple_profile_frames_are_placed_alike() {
    // The sequence layer is unit 0; an I picture, a skipped one (one byte) and a P picture
    // follow, each frame whole.
    let i = pack(&[
        (0, 2),
        (0, 1),
        (0, 7),
        (9, 5),
        (0, 1),
        (0, 1),
        (0, 1),
        (0xAB, 8),
    ]);
    let p = pack(&[
        (1, 2),
        (1, 1),
        (9, 5),
        (1, 1),
        (0, 5),
        (0, 4),
        (0, 1),
        (0, 1),
    ]);
    let units = [sequence_layer([0, 0, 0, 0]), i, vec![0x40], p];
    assert_eq!(placed(&units), tags(&[1, 2, 3]));
}

#[test]
fn main_profile_b_pictures_are_placed_alike() {
    // STRUCT_C of the Main profile with MAXBFRAMES 1, so PTYPE is coded 1b P, 01b I, 00b B
    // (table 34): the profile, twelve bits of tools off, MAXBFRAMES, QUANTIZER, FINTERPFLAG
    // and a reserved 1.
    let struct_c: [u8; 4] = pack(&[(4, 4), (0, 21), (1, 3), (0, 3), (1, 1)])
        .try_into()
        .unwrap();
    // FRMCNT, PTYPE, then: BF, PQINDEX and the transform tables of an I picture;
    let i = pack(&[
        (0, 2),
        (1, 2),
        (0, 7),
        (9, 5),
        (0, 1),
        (0, 1),
        (0, 1),
        (0xAB, 8),
    ]);
    // PQINDEX, the motion vector mode, a raw bitplane and the tables of a P picture;
    let p = pack(&[
        (1, 2),
        (1, 1),
        (9, 5),
        (1, 1),
        (0, 5),
        (0, 4),
        (0, 1),
        (0, 1),
    ]);
    // BFRACTION, PQINDEX, MVMODE, two raw bitplanes and the tables of a B picture.
    let mut b = vec![(2, 2), (0, 2), (0, 3), (9, 5), (1, 1)];
    b.extend(RAW.iter().chain(&RAW).chain(&[(0, 4), (0, 1), (0, 1)]));
    b.push((0xAB, 8));
    let units = [sequence_layer(struct_c), i, p.clone(), pack(&b), p];
    // Decoded I P B P (units 1 to 4) and put out I B P P.
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for (n, u) in units.iter().enumerate() {
        stream.set_tag(Some(n as u64));
        stream.push(u, &mut steps).unwrap();
    }
    stream.finish(&mut steps).unwrap();
    let kinds: Vec<_> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(job.header.kind),
            _ => None,
        })
        .collect();
    use PictureType::{B, I, P};
    assert_eq!(kinds, [I, P, B, P]);
    let own: Vec<_> = did(&steps)
        .into_iter()
        .filter_map(|d| match d {
            Did::Output(_, _, tag) => tag,
            Did::Decode(..) => None,
        })
        .collect();
    assert_eq!(own, [1, 3, 2, 4]);
    assert_eq!(placed(&units), tags(&[1, 2, 3, 4]));
}
