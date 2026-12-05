use super::*;

fn frames(p: &Packet) -> Vec<(usize, usize)> {
    p.frames[..p.count].to_vec()
}

#[test]
fn reads_the_table_of_contents() {
    // Table 2: configurations 0 to 11 SILK, 12 to 15 hybrid, 16 to 31 CELT.
    let toc = Toc::new((1 << 3) | 4 | 2);
    assert_eq!((toc.config, toc.stereo, toc.code), (1, true, 2));
    assert_eq!(toc.mode(), Mode::Silk);
    assert_eq!(toc.bandwidth(), Bandwidth::Narrow);
    assert_eq!(toc.frame_samples(), 960);
    assert_eq!(Toc::new(11 << 3).frame_samples(), 2880);
    assert_eq!(Toc::new(6 << 3).bandwidth(), Bandwidth::Medium);
    let hybrid = Toc::new(15 << 3);
    assert_eq!(
        (hybrid.mode(), hybrid.bandwidth(), hybrid.frame_samples()),
        (Mode::Hybrid, Bandwidth::Full, 960)
    );
    let celt = Toc::new(16 << 3);
    assert_eq!(
        (celt.mode(), celt.bandwidth(), celt.frame_samples()),
        (Mode::Celt, Bandwidth::Narrow, 120)
    );
    assert_eq!(Toc::new(22 << 3).bandwidth(), Bandwidth::Wide);
    assert_eq!(Toc::new(25 << 3).bandwidth(), Bandwidth::SuperWide);
    assert_eq!(Toc::new(31 << 3).frame_samples(), 960);
}

#[test]
fn code_0_is_one_frame() {
    let p = Packet::parse(&[0xf8, 1, 2, 3], false).unwrap();
    assert_eq!((p.count, frames(&p)), (1, vec![(1, 3)]));
    assert_eq!(p.samples(), 960);
    // A frame may be empty: a frame to conceal.
    assert_eq!(
        frames(&Packet::parse(&[0xf8], false).unwrap()),
        vec![(1, 0)]
    );
}

#[test]
fn code_1_is_two_equal_frames() {
    let p = Packet::parse(&[0xf9, 1, 2, 3, 4], false).unwrap();
    assert_eq!(frames(&p), vec![(1, 2), (3, 2)]);
    assert!(
        Packet::parse(&[0xf9, 1, 2, 3], false).is_err(),
        "an odd length"
    );
}

#[test]
fn code_2_codes_the_first_length() {
    let p = Packet::parse(&[0xfa, 1, 9, 8, 7], false).unwrap();
    assert_eq!(frames(&p), vec![(2, 1), (3, 2)]);
    // A length of 252 or more takes a second byte: 4 * second + first.
    let mut data = vec![0xfa, 252, 1];
    data.extend(vec![0; 256 + 10]);
    assert_eq!(
        frames(&Packet::parse(&data, false).unwrap()),
        vec![(3, 256), (259, 10)]
    );
    assert!(
        Packet::parse(&[0xfa, 5, 1], false).is_err(),
        "longer than the packet"
    );
    assert!(
        Packet::parse(&[0xfa, 253], false).is_err(),
        "a length cut short"
    );
}

#[test]
fn code_3_counts_frames_and_padding() {
    // Three equal frames of two bytes.
    let p = Packet::parse(&[0xfb, 3, 1, 1, 2, 2, 3, 3], false).unwrap();
    assert_eq!(frames(&p), vec![(2, 2), (4, 2), (6, 2)]);
    // Two frames of different lengths, with two bytes of padding at the end.
    let p = Packet::parse(&[0xfb, 0xc2, 2, 1, 9, 8, 7, 0, 0], false).unwrap();
    assert_eq!(frames(&p), vec![(4, 1), (5, 2)]);
    assert_eq!(p.len, 9);
    // Padding of 255 means 254 bytes and another length byte.
    let mut data = vec![0xfb, 0x41, 255, 1];
    data.extend([7; 3]);
    data.extend(vec![0; 255]);
    assert_eq!(frames(&Packet::parse(&data, false).unwrap()), vec![(4, 3)]);
    assert!(Packet::parse(&[0xfb, 0], false).is_err(), "no frames");
    assert!(
        Packet::parse(&[0xfb, 0x41, 9, 0], false).is_err(),
        "padding past the end"
    );
    assert!(
        Packet::parse(&[0xfb, 3, 1, 1], false).is_err(),
        "equal frames that don't divide"
    );
    // 120 ms at most: 49 frames of 2.5 ms are too many, and so are three of 60 ms.
    assert!(Packet::parse(&[0x83, 49], false).is_err());
    assert!(Packet::parse(&[0x1b, 3], false).is_err());
    assert_eq!(Packet::parse(&[0x1b, 2], false).unwrap().samples(), 5760);
}

#[test]
fn frames_are_at_most_1275_bytes() {
    let mut data = vec![0xf8];
    data.extend(vec![0; 1276]);
    assert!(Packet::parse(&data, false).is_err());
    data.pop();
    assert!(Packet::parse(&data, false).is_ok());
}

#[test]
fn self_delimiting_codes_the_last_length() {
    // Code 0 with its length, then the next stream's bytes.
    let p = Packet::parse(&[0xf8, 2, 5, 6, 99, 98], true).unwrap();
    assert_eq!((frames(&p), p.len), (vec![(2, 2)], 4));
    // Code 1: one length for both frames.
    let p = Packet::parse(&[0xf9, 1, 5, 6, 99], true).unwrap();
    assert_eq!((frames(&p), p.len), (vec![(2, 1), (3, 1)], 4));
    // Code 2: both lengths coded.
    let p = Packet::parse(&[0xfa, 1, 2, 5, 6, 7, 99], true).unwrap();
    assert_eq!((frames(&p), p.len), (vec![(3, 1), (4, 2)], 6));
    // Code 3 equal frames: the count, then one length.
    let p = Packet::parse(&[0xfb, 2, 1, 5, 6, 99], true).unwrap();
    assert_eq!((frames(&p), p.len), (vec![(3, 1), (4, 1)], 5));
    assert!(
        Packet::parse(&[0xf8, 5, 1], true).is_err(),
        "longer than the data"
    );
    // Code 2: a last length that fits what was left before its own byte, but not after.
    assert!(Packet::parse(&[0xfa, 1, 1, 9], true).is_err());
    assert!(
        Packet::parse(&[0xfb, 3, 2, 0, 0, 0, 0], true).is_err(),
        "frames past the end"
    );
}

#[test]
fn an_empty_packet_is_truncated() {
    assert_eq!(Packet::parse(&[], false), Err(Error::Truncated { at: 0 }));
}
