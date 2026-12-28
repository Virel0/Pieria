use std::path::PathBuf;

use pieria_headers::h264::parse_slice_header;

use super::*;
use crate::stills::decoding::engines::annex_b;

/// The NAL units of a committed Annex B stream, `crate/name` under `crates/`.
fn units(path: &str) -> Vec<Vec<u8>> {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(path);
    let data = std::fs::read(file).unwrap();
    annex_b(&data).into_iter().map(<[u8]>::to_vec).collect()
}

/// What `classify` makes of each frame of `stream`, one picture's slices a frame, with the
/// parameter sets before a picture in its frame.
fn classes(stream: &[Vec<u8>]) -> Vec<Class> {
    let mut sets = Sets::new(&Limits::default());
    let mut frames: Vec<Vec<&[u8]>> = Vec::new();
    let mut sets_pending = Vec::new();
    for unit in stream {
        match unit[0] & 0x1F {
            SPS | PPS => sets_pending.push(unit.as_slice()),
            _ => {
                let mut frame = std::mem::take(&mut sets_pending);
                frame.push(unit.as_slice());
                frames.push(frame);
            }
        }
    }
    frames.iter().map(|f| sets.classify(f)).collect()
}

#[test]
fn tells_idr_pictures_frames_fields_and_the_rest_apart() {
    use Class::{Field, Idr, Plain};
    // Progressive frames with a B-pyramid: an IDR picture (its parameter sets in its frame),
    // then slices of other frames, one a frame.
    let pyramid = classes(&units("pieria-cli/tests/files/h264-pyramid-176x144.h264"));
    assert_eq!(&pyramid[..4], [Idr, Plain, Plain, Plain]);
    assert!(pyramid.contains(&Idr) && !pyramid.contains(&Field));
    // MBAFF frames are frames.
    let mbaff = classes(&units("pieria-h264/tests/files/mbaff-cabac.h264"));
    assert_eq!(mbaff[0], Idr);
    assert!(mbaff[1..].iter().all(|&c| c == Plain), "{mbaff:?}");
    // Field pictures: an IDR field, then fields.
    let fields = classes(&units("pieria-h264/tests/files/paff-fields.h264"));
    assert_eq!(fields[0], Idr);
    assert!(fields[1..].iter().all(|&c| c == Field), "{fields:?}");
}

#[test]
fn keeps_frames_whose_sets_or_units_change_what_comes_next() {
    let stream = units("pieria-cli/tests/files/h264-pyramid-176x144.h264");
    let (sps, pps, idr, slice) = (&stream[0], &stream[1], &stream[2], &stream[3]);
    let mut sets = Sets::new(&Limits::default());
    // A slice before the sets it names doesn't read.
    assert_eq!(sets.classify(&[slice]), Class::Other);
    assert_eq!(sets.classify(&[sps, pps]), Class::Other);
    assert_eq!(sets.classify(&[slice]), Class::Plain);
    // A frame carrying parameter sets, a data partition, a unit with the forbidden bit, or no
    // slice at all is kept, as is the slice with them.
    assert_eq!(sets.classify(&[pps, slice]), Class::Other);
    assert_eq!(sets.classify(&[&[0x02, 0x80], slice]), Class::Other);
    assert_eq!(sets.classify(&[&[0x86, 0x80], slice]), Class::Other);
    assert_eq!(sets.classify(&[&[0x06, 0x05, 0x80]]), Class::Other);
    // Units the decoder passes over don't keep it: SEI, an access unit delimiter.
    assert_eq!(
        sets.classify(&[&[0x09, 0x10], &[0x06, 0x05, 0x80], slice]),
        Class::Plain
    );
    assert_eq!(sets.classify(&[idr, slice]), Class::Idr);
}

#[test]
fn an_idr_picture_dropping_the_pictures_waiting_is_no_end() {
    let stream = units("pieria-cli/tests/files/h264-pyramid-176x144.h264");
    let (sps, pps, idr) = (&stream[0], &stream[1], &stream[2]);
    let mut sets = Sets::new(&Limits::default());
    sets.classify(&[sps, pps]);
    let (s, p) = sets.of(idr).unwrap();
    let header = |nal: &[u8]| parse_slice_header(nal, s, p, &Limits::default()).unwrap();
    // The same IDR slice with `no_output_of_prior_pics_flag` set: the one bit of its first
    // bytes whose change sets it and nothing else.
    let original = header(idr);
    let dropping = (8..64)
        .map(|bit| {
            let mut nal = idr.clone();
            nal[bit / 8] ^= 0x80 >> (bit % 8);
            nal
        })
        .find(|nal| {
            let Ok(h) = parse_slice_header(nal, s, p, &Limits::default()) else {
                return false;
            };
            let set = matches!(
                h.dec_ref_pic_marking,
                Some(RefPicMarking::Idr {
                    no_output_of_prior_pics: true,
                    ..
                })
            );
            set && SliceHeader {
                dec_ref_pic_marking: original.dec_ref_pic_marking.clone(),
                ..h
            } == original
        })
        .unwrap();
    assert_eq!(sets.classify(&[idr]), Class::Idr);
    assert_eq!(sets.classify(&[&dropping]), Class::Other);
}

use pieria_headers::h264::SliceHeader;

/// Which of `frames` (time and class, in decoding order) the tail leaves out, the frames read
/// `ahead` of each, those shown at a time in `measured` measured, from the first keyframe at
/// `first_key`.
fn left_out(frames: &[(i64, Class)], measured: &[i64], ahead: usize, first_key: i64) -> Vec<i64> {
    let mut tail = Tail::new(&Limits::default(), &[]);
    let mut out = Vec::new();
    for (i, &frame) in frames.iter().enumerate() {
        let rest = frames.get(i + 1..).unwrap_or_default();
        let seen = rest.iter().take(ahead).copied();
        let end = rest.len() <= ahead;
        if tail.leaves_out(frame, seen, (end, Some(first_key)), |t| {
            measured.contains(&t)
        }) {
            out.push(frame.0);
        }
    }
    out
}

#[test]
fn leaves_out_the_frames_after_the_last_measured_before_an_idr_picture() {
    use Class::{Idr, Plain};
    // I P B B P B B | I ... in decoding order, shown 0 3 1 2 6 4 5 | 7.
    let gop = [
        (0, Idr),
        (3, Plain),
        (1, Plain),
        (2, Plain),
        (6, Plain),
        (4, Plain),
        (5, Plain),
        (7, Idr),
        (8, Plain),
    ];
    // Measuring 2: everything decoded after it up to the IDR picture is left out, references
    // too.
    assert_eq!(left_out(&gop, &[2, 8], 16, 0), [6, 4, 5]);
    // Measuring 5, decoded last: nothing; measuring 4, which 6 is decoded before: 5 alone.
    assert_eq!(left_out(&gop, &[5, 8], 16, 0), Vec::<i64>::new());
    assert_eq!(left_out(&gop, &[4, 8], 16, 0), [5]);
    // The IDR picture not yet read: only once it is.
    assert_eq!(left_out(&gop, &[2, 8], 2, 0), [4, 5]);
    // At the end, with nothing measured after, without an IDR picture.
    assert_eq!(left_out(&gop[..7], &[2], 16, 0), [6, 4, 5]);
    assert_eq!(left_out(&gop[..7], &[2], 1, 0), [4, 5]);
}

#[test]
fn keeps_the_frames_before_anything_uncertain() {
    use Class::{Field, Idr, Other, Plain};
    let gop = |middle: Class| [(0, Idr), (1, Plain), (2, middle), (3, Plain), (4, Idr)];
    // A frame with parameter sets is no end, nor is a field.
    assert_eq!(left_out(&gop(Other), &[1], 16, 0), [3]);
    assert_eq!(left_out(&gop(Field), &[1], 16, 0), Vec::<i64>::new());
    // An I picture that isn't IDR (an open GOP, a recovery point) holds slices of a non-IDR
    // frame, so it is classed `Plain`: no end, left out only up to a later IDR picture with
    // nothing measured between, and kept where a picture after it is measured (an open
    // GOP's B-frames, decoded after it and shown before it).
    let open = [
        (0, Idr),
        (1, Plain),
        (5, Plain),
        (3, Plain),
        (4, Plain),
        (6, Idr),
    ];
    assert_eq!(left_out(&open, &[1], 16, 0), [5, 3, 4]);
    assert_eq!(left_out(&open, &[4], 16, 0), Vec::<i64>::new());
    assert_eq!(left_out(&open[..5], &[1], 16, 0), [5, 3, 4]);
    // A frame after a field isn't left out either: it may be the field's other field.
    assert_eq!(
        left_out(
            &[(0, Idr), (1, Field), (2, Plain), (3, Plain), (4, Idr)],
            &[],
            16,
            0
        ),
        [3]
    );
    // A frame shown before the first keyframe fed is a leading picture: kept.
    assert_eq!(left_out(&gop(Plain), &[], 16, 2), [2, 3]);
    assert_eq!(left_out(&gop(Plain), &[], 16, 0), [1, 2, 3]);
}

/// Each chunk of a committed WebM file, and whether the file says it is a keyframe.
fn chunks(path: &str) -> Vec<(Vec<u8>, bool)> {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(path);
    let limits = Limits::default();
    let opened = crate::stills::reading::open_video(&file.into_os_string(), None, &limits).unwrap();
    let mut out = Vec::new();
    opened
        .each_frame(None, &limits, &mut |f| {
            out.push((f.data, f.keyframe));
            Ok(std::ops::ControlFlow::Continue(()))
        })
        .unwrap();
    out
}

#[test]
fn tells_vp9_key_frames_the_other_frames_and_the_rest_apart() {
    use Class::{Idr, Other, Plain};
    // Chunks with a hidden frame and a shown one among them, and frames shown again.
    let stream = chunks("pieria-cli/tests/files/vp9-altref-256x144.webm");
    assert!(stream.iter().any(|(c, _)| frames(c).unwrap().len() == 2));
    let mut tail = Tail::vp9();
    for (chunk, key) in &stream {
        let class = tail.classify(&[chunk]);
        assert_eq!(class, if *key { Idr } else { Plain });
    }
    // Before a key frame nothing reads; after one that doesn't, nothing up to the next.
    let (key, inter) = (stream[0].0.as_slice(), stream[1].0.as_slice());
    let mut tail = Tail::vp9();
    assert_eq!(tail.classify(&[inter]), Other);
    assert_eq!(tail.classify(&[key]), Idr);
    assert_eq!(tail.classify(&[&inter[..2]]), Other);
    assert_eq!(tail.classify(&[inter]), Other);
    assert_eq!(tail.classify(&[key]), Idr);
    assert_eq!(tail.classify(&[inter]), Plain);
    // A chunk that isn't there loses what was read, too.
    assert_eq!(tail.classify(&[]), Other);
    assert_eq!(tail.classify(&[inter]), Other);
    // A hidden frame alone shows nothing.
    let both = stream
        .iter()
        .map(|(c, _)| frames(c).unwrap())
        .position(|f| f.len() == 2)
        .unwrap();
    let mut tail = Tail::vp9();
    for (chunk, _) in &stream[..both] {
        tail.classify(&[chunk]);
    }
    let hidden = frames(&stream[both].0).unwrap()[0];
    assert_eq!(tail.classify(&[hidden]), Other);
}
