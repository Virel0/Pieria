#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

fn sync(substream_info: u8, assignment_8ch: u16) -> MajorSync {
    MajorSync {
        sample_rate: 48_000,
        frame: 40,
        substreams: 4,
        substream_info,
        modifier_2ch: 0,
        assignment_6ch: 0b1111,
        assignment_8ch,
        flags: 0,
    }
}

#[test]
fn takes_the_largest_presentation_carried_in_every_substream_up_to_its_last() {
    let seven_one = 0b100_1111;
    assert_eq!(presentation(&sync(0x7C, seven_one)).unwrap().top, 2);
    assert_eq!(presentation(&sync(0x3C, seven_one)).unwrap().top, 1);
    assert_eq!(presentation(&sync(0x14, seven_one)).unwrap().top, 0);
}

#[test]
fn refuses_illegal_and_unobserved_codes() {
    let seven_one = 0b100_1111;
    // 8-channel bits 000 and 6-channel bits 00 are illegal; an 8-channel copy of a 6-channel
    // presentation in substreams 0 and 1 needs that one carried there.
    for info in [0x0C, 0x10, 0x34] {
        assert!(
            matches!(
                presentation(&sync(info, seven_one)),
                Err(Error::Invalid { .. })
            ),
            "{info:#x}"
        );
    }
    // Carried in substreams 0 and 2, or 1 alone: never observed.
    for info in [0x5C, 0x28, 0x18] {
        assert!(
            matches!(
                presentation(&sync(info, seven_one)),
                Err(Error::Unsupported { .. })
            ),
            "{info:#x}"
        );
    }
}

#[test]
fn refuses_more_than_eight_channels() {
    // L/R, C, LFE, Ls/Rs, Tfl/Tfr and Lb/Rb: ten channels.
    assert!(matches!(
        presentation(&sync(0x7C, 0b101_1111)),
        Err(Error::Unsupported { .. })
    ));
}
