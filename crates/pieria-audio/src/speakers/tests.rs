use super::*;
use pieria_headers::ac3::location;

#[test]
fn splits_pairs_left_first_in_the_decoders_order() {
    use pieria_probe::speakers::LFE1;
    let five_one =
        location::L | location::C | location::R | location::LS | location::RS | location::LFE;
    assert_eq!(from_locations(five_one), [L, C, R, LS, RS, LFE1]);
    let seven_one = five_one | location::LRS_RRS;
    assert_eq!(from_locations(seven_one), [L, C, R, LS, RS, LSR, RSR, LFE1]);
    assert_eq!(from_locations(location::C), [C]);
}

#[test]
fn every_order_has_its_channel_count() {
    for channels in 0..=10u8 {
        assert_eq!(xiph(channels).len(), usize::from(channels));
    }
    for (code, channels) in [
        (1, 1),
        (3, 2),
        (4, 3),
        (6, 4),
        (7, 4),
        (8, 5),
        (9, 6),
        (10, 7),
        (11, 8),
    ] {
        assert_eq!(blu_ray(code).map(|o| o.len()), Some(channels));
    }
    // Codes the header reader refuses, as no file had them.
    assert_eq!(blu_ray(2), None);
    assert_eq!(blu_ray(12), None);
}

#[test]
fn alac_names_its_speakers_only_in_the_described_order() {
    let mut cookie = [
        0, 0, 0x10, 0, 0, 16, 40, 10, 14, 8, 0, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xAC, 0x44,
    ]
    .to_vec();
    for channels in 1..=8u8 {
        cookie[9] = channels;
        let config = pieria_alac::Config::parse(&cookie).unwrap();
        let order = alac(&config);
        assert_eq!(order.len(), usize::from(channels));
        assert!(order.iter().all(|&s| s != 0));
    }
    // A layout other than the description's for 8 channels (MPEG_7_1_B).
    cookie.extend([0, 0, 0, 24]);
    cookie.extend(b"chan");
    cookie.extend([0, 0, 0, 0, 0, 0x80, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0]);
    let config = pieria_alac::Config::parse(&cookie).unwrap();
    assert_eq!(alac(&config), unknown(8));
}

#[test]
fn wavpack_names_speakers_by_its_mask() {
    use pieria_probe::speakers::LFE1;
    assert_eq!(wavpack(0x3F, 6), [L, R, C, LFE1, LS, RS]);
    assert_eq!(wavpack(0, 1), [C]);
    assert_eq!(wavpack(0, 2), [L, R]);
    assert_eq!(wavpack(0, 3), unknown(3));
}
