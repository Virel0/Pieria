use super::*;
use crate::test_bits::{pack, se};

/// The deltas that code `values` in full, each from the one before (8 before the first).
pub(crate) fn coded(values: &[u8]) -> Vec<(u64, u32)> {
    let mut last = 8i64;
    let mut fields = Vec::new();
    for &v in values {
        let delta = (i64::from(v) - last + 128).rem_euclid(256) - 128;
        fields.push(se(delta));
        last = i64::from(v);
    }
    fields
}

fn read_from(
    fields: &[(u64, u32)],
    count: usize,
    sequence: Option<&ScalingLists>,
) -> ScalingMatrix {
    let data = pack(fields);
    read(&mut BitReader::new(&data), count, sequence, Ranges::Checked).unwrap()
}

#[test]
fn fall_back_rule_a_takes_defaults_and_earlier_lists() {
    let intra: Vec<u8> = (1..=16).collect();
    let eight: Vec<u8> = (100..164).collect();
    let mut fields = vec![(1, 1)];
    fields.extend(coded(&intra)); // list 0 sent
    fields.extend([(0, 1), (0, 1)]); // 1 and 2 fall back to 0, then to 1
    fields.extend([(1, 1), se(-8)]); // 3: "use the default"
    fields.extend([(0, 1), (0, 1)]); // 4 and 5 fall back to 3
    fields.push((0, 1)); // 6: Default_8x8_Intra
    fields.push((1, 1));
    fields.extend(coded(&eight)); // 7 sent
    let m = read_from(&fields, 8, None);
    assert_eq!(m.present, 0b1000_1001);
    assert_eq!(m.use_default, 0b1000);
    let intra: [u8; 16] = intra.try_into().unwrap();
    let [default_intra, default_inter] = DEFAULT_4X4;
    let default_inter_ = default_inter;
    assert_eq!(
        m.lists.list_4x4,
        [
            intra,
            intra,
            intra,
            default_inter,
            default_inter_,
            default_inter
        ]
    );
    let eight: [u8; 64] = eight.try_into().unwrap();
    assert_eq!(m.lists.list_8x8[..2], [DEFAULT_8X8[0], eight]);
    // 4:2:0 sends no chroma 8x8 lists: Cb's and Cr's take the luma ones.
    assert_eq!(
        m.lists.list_8x8[2..],
        [DEFAULT_8X8[0], eight, DEFAULT_8X8[0], eight]
    );
    assert_eq!(default_intra[0], 6, "Default_4x4_Intra starts at 6");
}

#[test]
fn fall_back_rule_b_takes_the_sequences_lists() {
    let mut sequence = ScalingLists::FLAT;
    sequence.list_4x4[0] = [20; 16];
    sequence.list_4x4[3] = [30; 16];
    sequence.list_8x8[0] = [40; 64];
    sequence.list_8x8[1] = [50; 64];
    sequence.list_4x4[1] = [99; 16]; // a chroma list rule B never reaches
    // Nothing sent but list 4, which is all 7s: sent as 7 then a stop (a delta back to 0).
    let mut fields = vec![(0, 1); 4];
    fields.extend([(1, 1), se(-1), se(-7)]);
    fields.extend([(0, 1); 3]);
    let m = read_from(&fields, 8, Some(&sequence));
    assert_eq!(m.present, 1 << 4);
    assert_eq!(
        m.lists.list_4x4,
        [[20; 16], [20; 16], [20; 16], [30; 16], [7; 16], [7; 16]]
    );
    assert_eq!(
        m.lists.list_8x8,
        [[40; 64], [50; 64], [40; 64], [50; 64], [40; 64], [50; 64]]
    );
}

#[test]
fn reads_only_the_lists_counted() {
    // A picture parameter set without 8x8 transforms sends six lists: the 8x8 ones fall back.
    let m = read_from(&[(0, 6)], 6, None);
    assert_eq!((m.present, m.use_default), (0, 0));
    assert_eq!(
        m.lists.list_8x8,
        [
            DEFAULT_8X8[0],
            DEFAULT_8X8[1],
            DEFAULT_8X8[0],
            DEFAULT_8X8[1],
            DEFAULT_8X8[0],
            DEFAULT_8X8[1]
        ]
    );
}

#[test]
fn refuses_deltas_out_of_range_and_lists_cut_short() {
    let data = pack(&[(1, 1), se(128)]);
    assert!(read(&mut BitReader::new(&data), 6, None, Ranges::Checked).is_err());
    let data = pack(&[(1, 1), se(1)]);
    assert!(
        read(&mut BitReader::new(&data), 6, None, Ranges::Checked).is_err(),
        "cut short"
    );
}
