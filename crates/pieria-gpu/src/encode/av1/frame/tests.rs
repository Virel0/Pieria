use super::*;
use crate::encode::RateControl;
use crate::encode::av1::tests::plan;

#[test]
fn plans_a_key_frame_then_frames_read_from_it_alone() {
    let key = frame(0, 0x7F);
    assert!(key.key);
    assert_eq!(key.refresh_frame_flags, 0xFF);
    assert_eq!(key.primary_ref_frame, PRIMARY_REF_NONE);
    assert_eq!((key.setup_slot, key.reference_slot), (KEY_SLOT, None));
    assert_eq!(key.reference_name_slots, [-1; 7]);
    for position in 1..6u32 {
        let f = frame(position, 0x7F);
        assert!(!f.key);
        assert_eq!(u32::from(f.order_hint), position);
        assert_eq!(f.refresh_frame_flags, 0, "never read again");
        assert_eq!(f.ref_frame_idx, [0; 7]);
        assert_eq!(
            f.ref_order_hint, [0; 8],
            "every reference frame holds the key frame"
        );
        assert_eq!(f.primary_ref_frame, 0);
        assert_eq!((f.setup_slot, f.reference_slot), (1, Some(KEY_SLOT)));
        assert_eq!(f.reference_name_slots, [0; 7]);
        assert_eq!(f.reference, Some((0, true)));
    }
    let some = frame(3, 0b100_0101);
    assert_eq!(some.reference_name_slots, [0, -1, 0, -1, -1, -1, 0]);
    let wrapped = frame(256, 0x7F);
    assert_eq!((wrapped.order_hint, wrapped.ref_order_hint[0]), (0, 0));
}

#[test]
fn passes_every_planned_frame() {
    let tools = plan(1920, 1080).av1.unwrap();
    for position in [0, 1, 2, 3, 255, 256, 32_767] {
        let f = frame(position, tools.caps.single_reference_name_mask);
        for rc in [RateControl::ConstantQp(120), RateControl::Vbr(1_000_000)] {
            assert_eq!(check_frame(&f, rc, &tools), Ok(()), "{position}");
        }
        assert!(f.setup_slot < SLOTS);
    }
}

#[test]
fn refuses_frames_the_session_or_driver_cant_take() {
    let tools = plan(1920, 1080).av1.unwrap();
    let rc = RateControl::ConstantQp(120);
    let (key, inter) = (frame(0, 0x7F), frame(1, 0x7F));
    let mut other_picture = inter.ref_order_hint;
    other_picture[0] = 5;
    let refused = [
        Av1Frame {
            setup_slot: 2,
            ..key
        },
        Av1Frame {
            reference_slot: Some(1),
            ..inter
        },
        Av1Frame {
            ref_frame_idx: [0, 0, 0, 8, 0, 0, 0],
            ..inter
        },
        Av1Frame {
            refresh_frame_flags: 0x01,
            ..key
        },
        Av1Frame {
            reference_name_slots: inter.reference_name_slots,
            ..key
        },
        Av1Frame {
            reference_name_slots: [-1; 7],
            ..inter
        },
        Av1Frame {
            reference_name_slots: [0, 1, 0, 0, 0, 0, 0],
            ..inter
        },
        // The names read a reference frame holding another picture than the one bound.
        Av1Frame {
            ref_order_hint: other_picture,
            ..inter
        },
        // An inter frame stored for later frames, whose reconstruction can't be trusted.
        Av1Frame {
            refresh_frame_flags: 0x01,
            ..inter
        },
        Av1Frame {
            reference: Some((0, false)),
            ..inter
        },
        Av1Frame {
            primary_ref_frame: 3,
            reference_name_slots: [0, 0, 0, -1, 0, 0, 0],
            ..inter
        },
    ];
    for f in refused {
        assert!(check_frame(&f, rc, &tools).is_err(), "{f:?}");
    }
    let only_last = Tools {
        caps: Av1Caps {
            single_reference_name_mask: 0x01,
            ..tools.caps
        },
        ..tools
    };
    assert!(
        check_frame(&inter, rc, &only_last).is_err(),
        "names past the driver's"
    );
    assert_eq!(check_frame(&frame(1, 0x01), rc, &only_last), Ok(()));
    assert!(check_frame(&key, RateControl::ConstantQp(0), &tools).is_err());
}
