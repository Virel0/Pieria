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
    ] {
        assert_eq!(blu_ray(code).map(|o| o.len()), Some(channels));
    }
    assert_eq!(blu_ray(11), None);
}
