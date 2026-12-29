use std::sync::{Arc, mpsc};

use pieria_h264enc::Shared;

use super::super::gpu_tests::file;
use super::*;

fn video(rotation: Option<i32>, mirrored: bool) -> Video {
    let files = file("h264-pyramid-176x144.mp4");
    let source = crate::open(&files).unwrap();
    let report = pieria_probe::probe(&source, &pieria_core::Limits::default()).unwrap();
    let pieria_probe::Details::Video(v) = &report.streams[0].details else {
        panic!("the first stream is the video");
    };
    Video {
        rotation,
        mirrored,
        ..v.clone()
    }
}

#[test]
fn a_quarter_turn_swaps_every_size() {
    let coded = video(Some(90), false);
    let upright = Upright::of(&coded).unwrap();
    assert_eq!((upright.video.width, upright.video.height), (144, 176));
    let wanted = Wanted {
        scale: Some([72, 88]),
        depth: Some(8),
        ..Wanted::default()
    };
    let of_coded = Wanted {
        scale: Some([88, 72]),
        ..wanted
    };
    assert_eq!(upright.of_coded(&wanted), of_coded);
    for (rotation, mirrored) in [(None, false), (Some(0), false), (Some(-180), true)] {
        let coded = video(rotation, mirrored);
        let upright = Upright::of(&coded).unwrap();
        assert_eq!((upright.video.width, upright.video.height), (176, 144));
        assert_eq!(upright.of_coded(&wanted), wanted);
        assert_eq!(upright.turn.is_some(), mirrored);
    }
}

#[test]
fn an_angle_between_quarter_turns_is_refused_with_status_4() {
    for angle in [45, -29, 1] {
        assert_eq!(turn(&video(Some(angle), false)).map_err(|f| f.code), Err(4));
    }
}

#[test]
fn the_pixels_shape_turns_with_the_picture() {
    // Pixels 4 wide and 3 high in the coded picture.
    let coded = Video {
        sample_aspect_ratio: Some((4, 3)),
        ..video(Some(-90), false)
    };
    let upright = Upright::of(&coded).unwrap();
    let movie = {
        let source = crate::open(&file("h264-pyramid-176x144.mp4"));
        pieria_mp4::read(&source.unwrap(), &pieria_core::Limits::default()).unwrap()
    };
    let file = File::Mp4(&movie);
    assert_eq!(upright.aspect((&file, 1), [144, 176]), Some([3, 4]));
    // Twice as wide as its shape: half as wide each.
    assert_eq!(upright.aspect((&file, 1), [288, 176]), Some([3, 8]));
}

fn picture(data: Vec<u8>, chroma: Chroma, depth: u8) -> Decoded {
    Decoded {
        data,
        chroma,
        shared: None,
        lent: None,
        size: [4, 2],
        depth,
        ns: 7,
        segment: 3,
    }
}

/// 4 by 2: luma 1 to 8, Cb 11 and 12, Cr 21 and 22; and the same counterclockwise.
const PLANES: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 21, 22];
const TURNED: [u8; 12] = [4, 8, 3, 7, 2, 6, 1, 5, 12, 11, 22, 21];

/// Planes as pairs of Cb and Cr.
fn pairs(p: [u8; 12]) -> Vec<u8> {
    [&p[..8], &[p[8], p[10], p[9], p[11]]].concat()
}

#[test]
fn turns_each_layout_of_picture() {
    let (_back, returned) = mpsc::channel();
    let mut turner = Turner::new(Turn::new(90, false));
    let wide = |p: Vec<u8>| -> Vec<u8> { p.iter().flat_map(|&s| [0x40, s]).collect() };
    for (data, chroma, depth, want) in [
        (PLANES.to_vec(), Chroma::Planes, 8, TURNED.to_vec()),
        (pairs(PLANES), Chroma::Pairs, 8, pairs(TURNED)),
        (wide(pairs(PLANES)), Chroma::Pairs, 10, wide(pairs(TURNED))),
    ] {
        let p = turner.upright(picture(data, chroma, depth), &returned);
        assert_eq!((p.data, p.chroma, p.size), (want, chroma, [2, 4]));
        assert_eq!((p.depth, p.ns, p.segment), (depth, 7, 3));
    }
    // One cut short comes out whole, as far as it goes.
    let p = turner.upright(picture(vec![1; 5], Chroma::Pairs, 8), &returned);
    assert_eq!(p.data.len(), 12);
}

/// A picture its decoder keeps, with 2 samples after each line.
#[derive(Debug)]
struct Padded;

impl Shared for Padded {
    fn plane(&self, plane: usize) -> (&[u8], usize) {
        match plane {
            0 => (&[1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0], 6),
            1 => (&[11, 12, 0, 0], 4),
            _ => (&[21, 22, 0, 0], 4),
        }
    }
}

#[test]
fn reads_a_picture_where_its_decoder_has_it() {
    let (back, returned) = mpsc::channel();
    let mut turner = Turner::new(Turn::new(90, false));
    let room = Vec::with_capacity(64);
    let at = room.as_ptr();
    back.send(room).unwrap();
    let shared = Decoded {
        shared: Some(Arc::new(Padded)),
        ..picture(Vec::new(), Chroma::Pairs, 8)
    };
    let p = turner.upright(shared, &returned);
    assert!(p.shared.is_none());
    assert_eq!((&p.data[..], p.chroma), (&TURNED[..], Chroma::Planes));
    // In a buffer the encoder gave back.
    assert_eq!(p.data.as_ptr(), at);
}

#[test]
fn a_picture_not_turned_is_handed_on_as_it_is() {
    let (_back, returned) = mpsc::channel();
    let p = picture(PLANES.to_vec(), Chroma::Planes, 8);
    let at = p.data.as_ptr();
    let p = Turner::new(None).upright(p, &returned);
    assert_eq!((p.data.as_ptr(), p.size), (at, [4, 2]));
    let shared = Decoded {
        shared: Some(Arc::new(Padded)),
        ..p
    };
    let p = Turner::new(None).upright(shared, &returned);
    assert!(p.shared.is_some());
}
