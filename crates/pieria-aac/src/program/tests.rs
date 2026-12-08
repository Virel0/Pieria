use super::*;
use crate::testing::Writer;

use Speaker::*;

/// A program configuration in a frame: front, side and back elements as (pair, tag), the
/// low-frequency tags, and the mixdown, associated and coupling fields set when `extras`.
fn program(
    front: &[(u32, u32)],
    side: &[(u32, u32)],
    back: &[(u32, u32)],
    low: &[u32],
    extras: bool,
) -> Vec<u8> {
    let mut w = Writer::default();
    w.put(5, 3).put(0, 4).put(1, 2).put(3, 4);
    w.put(front.len() as u32, 4)
        .put(side.len() as u32, 4)
        .put(back.len() as u32, 4);
    w.put(low.len() as u32, 2);
    let (associated, coupling) = if extras { (2, 3) } else { (0, 0) };
    w.put(associated, 3).put(coupling, 4);
    for width in [4, 4, 3] {
        w.put(u32::from(extras), 1);
        if extras {
            w.put(5, width);
        }
    }
    for &(pair, tag) in front.iter().chain(side).chain(back) {
        w.put(pair, 1).put(tag, 4);
    }
    for &tag in low {
        w.put(tag, 4);
    }
    w.put(0, 4 * associated + 5 * coupling);
    w.put(0, ((8 - w.len() % 8) % 8) as u32);
    let comment = if extras { b"comment".as_slice() } else { b"" };
    w.put(comment.len() as u32, 8);
    for &b in comment {
        w.put(u32::from(b), 8);
    }
    w.put(7, 3);
    w.bytes()
}

fn speakers(frame: &[u8]) -> Result<Vec<Speaker>, Error> {
    Program::from_frame(frame)
        .unwrap()
        .map(|p| p.speakers().to_vec())
}

/// Checks that a program's channels get `want`, with and without its other fields set.
fn lays_out(
    front: &[(u32, u32)],
    side: &[(u32, u32)],
    back: &[(u32, u32)],
    low: &[u32],
    want: &[Speaker],
) {
    assert_eq!(
        speakers(&program(front, side, back, low, false)).unwrap(),
        want
    );
    // The mixdowns, associated data and coupling channels, and a comment, change nothing.
    assert_eq!(
        speakers(&program(front, side, back, low, true)).unwrap(),
        want
    );
}

#[test]
fn lays_out_ffmpegs_encoders_programs_as_ffmpeg_does() {
    // 2.1, quad, hexagonal, 6.1 (back) and 7.1 (wide), as ffmpeg's encoder writes them.
    lays_out(
        &[(1, 0)],
        &[],
        &[],
        &[0],
        &[FrontLeft, FrontRight, LowFrequency],
    );
    lays_out(
        &[(1, 0)],
        &[],
        &[(1, 1)],
        &[],
        &[FrontLeft, FrontRight, BackLeft, BackRight],
    );
    let hexagonal = [
        FrontCentre,
        FrontLeft,
        FrontRight,
        BackLeft,
        BackRight,
        BackCentre,
    ];
    lays_out(&[(0, 0), (1, 0)], &[], &[(1, 1), (0, 1)], &[], &hexagonal);
    let back = [hexagonal.as_slice(), &[LowFrequency]].concat();
    lays_out(&[(0, 0), (1, 0)], &[], &[(1, 1), (0, 1)], &[0], &back);
    let wide = [
        FrontCentre,
        FrontLeftCentre,
        FrontRightCentre,
        FrontLeft,
        FrontRight,
        BackLeft,
        BackRight,
        LowFrequency,
    ];
    lays_out(&[(0, 0), (1, 0), (1, 1)], &[], &[(1, 2)], &[0], &wide);
}

#[test]
fn lays_out_pairs_of_singles_and_both_surround_pairs() {
    // Pairs of singles in front and at the side, and two low-frequency channels.
    let want = [
        FrontCentre,
        FrontLeft,
        FrontRight,
        SideLeft,
        SideRight,
        LowFrequency,
        LowFrequency2,
    ];
    lays_out(
        &[(0, 0), (0, 1), (0, 2)],
        &[(0, 3), (0, 4)],
        &[],
        &[0, 1],
        &want,
    );
    // Two back pairs without a side pair: the side pair, then the back pair.
    let want = [
        FrontLeft, FrontRight, SideLeft, SideRight, BackLeft, BackRight, BackCentre,
    ];
    lays_out(&[(1, 0)], &[], &[(1, 1), (1, 2), (0, 0)], &[], &want);
}

#[test]
fn refuses_what_ffmpeg_lays_out_otherwise() {
    let refused = |p: Vec<u8>| matches!(speakers(&p), Err(Error::Unsupported { .. }));
    // A single at the side; a front pair then a single; three front pairs; two side pairs; a
    // back single before a pair; two back pairs after a side pair; three low-frequency
    // channels; an element named twice.
    assert!(refused(program(&[(1, 0)], &[(0, 0)], &[], &[], false)));
    assert!(refused(program(&[(1, 0), (0, 0)], &[], &[], &[], false)));
    assert!(refused(program(
        &[(1, 0), (1, 1), (1, 2)],
        &[],
        &[],
        &[],
        false
    )));
    assert!(refused(program(
        &[(1, 0)],
        &[(1, 1), (1, 2)],
        &[],
        &[],
        false
    )));
    assert!(refused(program(
        &[(1, 0)],
        &[],
        &[(0, 0), (1, 1)],
        &[],
        false
    )));
    assert!(refused(program(
        &[(1, 0)],
        &[(1, 1)],
        &[(1, 2), (1, 3)],
        &[],
        false
    )));
    assert!(refused(program(&[(1, 0)], &[], &[], &[0, 1, 2], false)));
    assert!(refused(program(&[(0, 0), (0, 0)], &[], &[], &[], false)));
}

#[test]
fn reads_the_program_in_a_config() {
    // ffmpeg's encoder's quad config, with its library's version as the comment, then the SBR
    // extension saying there's none.
    let quad = [
        0x11, 0x80, 0x04, 0xC4, 0x04, 0x00, 0x21, 0x10, 0x0C, 0x4C, 0x61, 0x76, 0x63, 0x36, 0x33,
        0x2E, 0x31, 0x2E, 0x31, 0x30, 0x32, 0x56, 0xE5, 0x00,
    ];
    let p = Program::from_audio_specific_config(&quad).unwrap().unwrap();
    assert_eq!(p.speakers(), [FrontLeft, FrontRight, BackLeft, BackRight]);
    assert_eq!(p.channels(), 4);
    // AudioToolbox's octagonal, without a comment.
    let octagonal = [
        0x11, 0x80, 0x04, 0xC8, 0x48, 0x00, 0x01, 0x08, 0xC8, 0x20, 0x00,
    ];
    let p = Program::from_audio_specific_config(&octagonal)
        .unwrap()
        .unwrap();
    assert_eq!(
        p.speakers(),
        [
            FrontCentre,
            FrontLeft,
            FrontRight,
            SideLeft,
            SideRight,
            BackLeft,
            BackRight,
            BackCentre
        ]
    );
    // A channel configuration, and a frame that doesn't start with a program.
    assert_eq!(
        Program::from_audio_specific_config(&[0x11, 0x90]).unwrap(),
        None
    );
    assert!(Program::from_frame(&[0x00, 0x00]).is_none());
}

#[test]
fn a_frames_program_may_follow_fill_and_data_elements() {
    // A fill element of one byte, then a data element that aligns and holds none: 32 bits, so
    // the program after them aligns as it would first. Fill elements carrying SBR data aren't
    // stepped over: their place is after channels.
    let stereo = program(&[(1, 0)], &[], &[], &[], false);
    for (fill, want) in [(0x00, Some(vec![FrontLeft, FrontRight])), (0xD0, None)] {
        let mut w = Writer::default();
        w.put(6, 3).put(1, 4).put(fill, 8);
        w.put(4, 3).put(0, 4).put(1, 1).put(0, 8).put(0, 1);
        let frame = [w.bytes(), stereo.clone()].concat();
        let got = Program::from_frame(&frame).map(|p| p.unwrap().speakers().to_vec());
        assert_eq!(got, want, "{fill:#x}");
    }
    // A channel element first: no program before the channels.
    let mut w = Writer::default();
    w.put(0, 3).put(0, 4);
    assert!(Program::from_frame(&w.bytes()).is_none());
    // A program without channels is invalid, as ffmpeg makes it an error.
    let empty = program(&[], &[], &[], &[], false);
    assert!(matches!(
        Program::from_frame(&empty),
        Some(Err(Error::Invalid { .. }))
    ));
}
