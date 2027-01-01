use super::*;
use crate::h264::build::{Fields, PpsSpec, poc_type_0, sps_fields};
use crate::test_bits::{nal, se, ue};

/// Which HRDs the VUI gives; their two delays take 5 and 7 bits.
#[derive(Clone, Copy, PartialEq)]
enum Hrds {
    None,
    Nal,
    Vcl,
}

/// A sequence that may hold fields, its VUI saying whether picture timing messages carry
/// `pic_struct`.
fn sequence(pic_struct: bool, hrds: Hrds) -> Vec<u8> {
    coded(false, pic_struct, hrds)
}

/// The same, with frames coded as frames or fields by the macroblock pair or not.
fn coded(pairs: bool, pic_struct: bool, hrds: Hrds) -> Vec<u8> {
    let mut f = sps_fields(77, &[], 0, &poc_type_0(0), Some(pairs));
    f.pop();
    // The VUI: none of its first four parts.
    f.extend([(1, 1), (0, 1), (0, 1), (0, 1), (0, 1), (0, 1)]);
    for here in [hrds == Hrds::Nal, hrds == Hrds::Vcl] {
        f.push((u64::from(here), 1));
        if here {
            f.extend([ue(0), (0, 4), (0, 4), ue(0), ue(0), (0, 1)]);
            f.extend([(0, 5), (4, 5), (6, 5), (0, 5)]);
        }
    }
    if hrds != Hrds::None {
        f.push((0, 1)); // low_delay_hrd_flag
    }
    f.extend([(u64::from(pic_struct), 1), (0, 1)]);
    nal(0x67, &f)
}

/// A picture timing message with `pic_struct` after `before`, behind another message.
fn timing(before: &[(u64, u32)], pic_struct: u64) -> Vec<u8> {
    let bits: u32 = before.iter().map(|f| f.1).sum::<u32>() + 4;
    let mut f: Fields = vec![
        (5, 8),
        (1, 8),
        (0, 8),
        (1, 8),
        (u64::from(bits.div_ceil(8)), 8),
    ];
    f.extend(before);
    f.push((pic_struct, 4));
    f.push((0, bits.div_ceil(8) * 8 - bits));
    nal(0x06, &f)
}

/// An IDR picture's slice: a frame with the difference between its fields' order counts, or a
/// field.
fn slice(bottom: Option<i64>) -> Vec<u8> {
    let mut f = vec![ue(0), ue(7), ue(0), (0, 4)];
    match bottom {
        Some(delta) => f.extend([(0, 1), ue(0), (0, 4), se(delta)]),
        None => f.extend([(1, 1), (0, 1), ue(0), (0, 4)]),
    }
    f.extend([(0, 1), (0, 1), se(0)]);
    nal(0x65, &f)
}

fn picture() -> Vec<u8> {
    let spec = PpsSpec {
        bottom_field_pic_order: true,
        ..PpsSpec::default()
    };
    nal(0x68, &spec.fields())
}

fn shown(units: &[Vec<u8>]) -> Option<bool> {
    shown_as_fields(units.iter().map(Vec::as_slice))
}

#[test]
fn the_timing_message_says() {
    for (hrds, before) in [
        (Hrds::None, &[][..]),
        (Hrds::Nal, &[(31, 5), (127, 7)]),
        (Hrds::Vcl, &[(31, 5), (127, 7)]),
    ] {
        for (value, fields) in [
            (0, false),
            (7, false),
            (8, false),
            (1, true),
            (4, true),
            (6, true),
        ] {
            // The slice says the opposite.
            let units = [
                sequence(true, hrds),
                picture(),
                timing(before, value),
                slice(Some(i64::from(!fields))),
            ];
            assert_eq!(shown(&units), Some(fields), "pic_struct {value}");
        }
    }
}

#[test]
fn without_a_message_the_order_counts_say() {
    for (bottom, fields) in [
        (Some(0), false),
        (Some(1), true),
        (Some(-1), true),
        (None, true),
    ] {
        let units = [sequence(false, Hrds::None), picture(), slice(bottom)];
        assert_eq!(shown(&units), Some(fields), "{bottom:?}");
        // One the VUI says carries no `pic_struct`, and a reserved value, say nothing.
        for (carried, value) in [(false, 3), (true, 9)] {
            let units = [
                sequence(carried, Hrds::None),
                picture(),
                timing(&[], value),
                slice(bottom),
            ];
            assert_eq!(shown(&units), Some(fields), "{bottom:?}");
        }
    }
}

#[test]
fn frames_coded_by_the_macroblock_pair_are_fields_unless_said() {
    let sps = |pic_struct| coded(true, pic_struct, Hrds::None);
    let units = [sps(false), picture(), slice(Some(0))];
    assert_eq!(shown(&units), Some(true));
    let units = [sps(true), picture(), timing(&[], 0), slice(Some(0))];
    assert_eq!(shown(&units), Some(false));
}

#[test]
fn a_sequence_of_frames_holds_no_fields() {
    let sps = nal(0x67, &sps_fields(77, &[], 0, &poc_type_0(0), None));
    let slice = nal(0x65, &[ue(0), ue(7), ue(0), (0, 4), ue(0), (0, 4), se(1)]);
    assert_eq!(shown(&[sps, picture(), slice]), Some(false));
}

#[test]
fn missing_parts_leave_it_open() {
    let (sps, pps) = (sequence(false, Hrds::None), picture());
    assert_eq!(shown(&[]), None);
    assert_eq!(shown(&[sps.clone(), pps.clone()]), None);
    assert_eq!(shown(&[sps, slice(Some(0))]), None);
    assert_eq!(shown(&[pps, slice(Some(0))]), None);
    assert_eq!(shown(&[vec![]]), None);
}

/// How each picture of `units` is shown.
fn each(units: &[Vec<u8>]) -> Vec<Option<Shown>> {
    let mut structures = Structures::default();
    let limits = Limits::default();
    let taken = units.iter().map(|unit| structures.take(unit, &limits));
    let slices = units.iter().zip(taken);
    slices
        .filter(|(unit, _)| kind(unit) == Some(5))
        .map(|(_, shown)| shown)
        .collect()
}

#[test]
fn the_field_shown_first_is_told() {
    let sets = [sequence(true, Hrds::None), picture()];
    for (value, shown) in [
        (0, Shown::Whole),
        (1, Shown::TopFirst),
        (2, Shown::BottomFirst),
        (3, Shown::TopFirst),
        (4, Shown::BottomFirst),
        (5, Shown::TopFirst),
        (6, Shown::BottomFirst),
    ] {
        // A message is its own picture's alone: the next one's order counts say.
        let mut units = sets.to_vec();
        units.extend([timing(&[], value), slice(Some(0)), slice(Some(-1))]);
        let want = vec![Some(shown), Some(Shown::BottomFirst)];
        assert_eq!(each(&units), want, "pic_struct {value}");
    }
    let mut units = sets.to_vec();
    units.extend([slice(Some(1)), slice(None), slice(Some(0))]);
    let want = [Shown::TopFirst, Shown::TopFirst, Shown::Whole];
    assert_eq!(each(&units), want.map(Some));
    let pairs = coded(true, false, Hrds::None);
    let units = [pairs, picture(), slice(Some(0)), slice(Some(-1))];
    let want = [Shown::TopFirst, Shown::BottomFirst];
    assert_eq!(each(&units), want.map(Some));
}
