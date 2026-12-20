use pieria_core::Limits;
use pieria_headers::av1::{FrameType, Stream};

use super::Gop;
use crate::{Picture, Settings};

const SETTINGS: Settings = Settings {
    width: 16,
    height: 16,
    bit_depth: 8,
    quantizer: 100,
};

/// Codes a 16 × 16 picture of `value` and gives its frame type.
fn code(gop: &mut Gop, reader: &mut Stream, value: u16) -> FrameType {
    let (y, c) = (vec![value; 256], vec![128; 64]);
    let coded = gop
        .encode(&Picture {
            y: &y,
            u: &c,
            v: &c,
        })
        .unwrap();
    let frames = reader
        .temporal_unit(&coded.data, &Limits::default())
        .unwrap();
    frames[0].header.frame_type
}

#[test]
fn a_key_frame_that_fails_is_still_due_next() {
    let mut gop = Gop::new(SETTINGS, 3, &Limits::default()).unwrap();
    let mut reader = Stream::new();
    for value in [10, 20, 30] {
        code(&mut gop, &mut reader, value);
    }
    // The fourth picture is due as a key frame; a picture of the wrong size fails to code.
    let bad = vec![0u16; 3];
    assert!(
        gop.encode(&Picture {
            y: &bad,
            u: &bad,
            v: &bad
        })
        .is_err()
    );
    assert_eq!(code(&mut gop, &mut reader, 40), FrameType::Key);
    assert_eq!(code(&mut gop, &mut reader, 50), FrameType::Inter);
}

#[test]
fn the_reconstruction_is_kept_only_for_an_inter_frame_next() {
    let mut reader = Stream::new();
    let mut keys = Gop::new(SETTINGS, 1, &Limits::default()).unwrap();
    code(&mut keys, &mut reader, 10);
    assert!(keys.reference.is_none(), "key frames alone keep no copy");
    let mut reader = Stream::new();
    let mut gop = Gop::new(SETTINGS, 2, &Limits::default()).unwrap();
    code(&mut gop, &mut reader, 10);
    assert!(gop.reference.is_some());
    code(&mut gop, &mut reader, 20);
    assert!(gop.reference.is_none(), "a key frame comes next");
}

#[test]
fn the_reconstruction_is_given_only_when_asked() {
    let (y, c) = (vec![90u16; 256], vec![128u16; 64]);
    let picture = Picture {
        y: &y,
        u: &c,
        v: &c,
    };
    let mut plain = Gop::new(SETTINGS, 2, &Limits::default()).unwrap();
    let mut asking = plain.clone().with_reconstruction();
    // A key frame, then an inter frame.
    for _ in 0..2 {
        let (bare, full) = (
            plain.encode(&picture).unwrap(),
            asking.encode(&picture).unwrap(),
        );
        assert_eq!(bare.data, full.data, "the stream is the same either way");
        let sizes = |planes: &[Vec<u16>; 3]| planes.each_ref().map(Vec::len);
        assert_eq!(sizes(&full.reconstruction), [256, 64, 64]);
        assert_eq!(sizes(&bare.reconstruction), [0, 0, 0]);
        // No copy was made: the planes hold no memory.
        assert!(bare.reconstruction.iter().all(|p| p.capacity() == 0));
    }
}
