use super::*;
use crate::test_bits::{pack, ue};

fn entries(deltas: &[i32]) -> Vec<RpsEntry> {
    deltas
        .iter()
        .map(|&delta_poc| RpsEntry {
            delta_poc,
            used_by_curr_pic: true,
        })
        .collect()
}

fn deltas(set: &ShortTermRps) -> (Vec<i32>, Vec<i32>) {
    let of = |e: &[RpsEntry]| e.iter().map(|e| e.delta_poc).collect();
    (of(&set.negative), of(&set.positive))
}

/// The pictures at −1, −3 and +2.
fn reference() -> ShortTermRps {
    ShortTermRps {
        inter_ref_pic_set_prediction: None,
        negative: entries(&[-1, -3]),
        positive: entries(&[2]),
    }
}

#[test]
fn an_explicit_set_counts_out_from_the_current_picture() {
    // Two negatives (deltas 1 and 2: −1, −3), one positive (delta 2: +2), each used.
    // Bits: 011 | 010 | 1 1 | 010 1 | 010 1, the bits the probe's own reader was tested with.
    let data = [0b0110_1011, 0b0101_0101, 0];
    let mut r = BitReader::new(&data);
    let set = read(&mut r, 0, &[], false, 16).unwrap();
    assert_eq!(deltas(&set), (vec![-1, -3], vec![2]));
    assert_eq!(set.delta_poc_s0_minus1(), [0, 1]);
    assert_eq!(set.delta_poc_s1_minus1(), [1]);
    assert_eq!(set.inter_ref_pic_set_prediction, None);
}

#[test]
fn a_predicted_set_takes_its_pictures_from_the_one_before() {
    // Predicting with deltaRps = −1 (sign 1, abs_delta_rps_minus1 0) and every entry kept
    // moves the reference's pictures to −2, −4, +1, and adds −1 (7-61, 7-62).
    let data = pack(&[(1, 1), (1, 1), ue(0), (0b1111, 4)]);
    let mut r = BitReader::new(&data);
    let set = read(&mut r, 1, &[reference()], false, 16).unwrap();
    assert_eq!(deltas(&set), (vec![-1, -2, -4], vec![1]));
    let inter = set.inter_ref_pic_set_prediction.unwrap();
    assert!(inter.delta_rps_sign);
    assert_eq!(
        (inter.used_by_curr_pic_flag, inter.use_delta_flag),
        (0b1111, 0b1111)
    );
    // Keeping nothing: each of the four entries has a used flag of 0 and a use_delta flag of 0.
    let data = pack(&[(1, 1), (1, 1), ue(0), (0, 8)]);
    let mut r = BitReader::new(&data);
    let set = read(&mut r, 1, &[reference()], false, 16).unwrap();
    assert_eq!(deltas(&set), (vec![], vec![]));
}

#[test]
fn a_predicted_set_keeps_entries_unused_by_the_picture() {
    // deltaRps = +2: −1 → +1, −3 → −1, +2 → +4, and +2 itself. Entry 0 (−1 → +1) is kept but
    // unused (used 0, use_delta 1); entry 2 (+2 → +4) is dropped (used 0, use_delta 0).
    let data = pack(&[
        (1, 1),
        (0, 1),
        ue(1),
        (0, 1),
        (1, 1),
        (1, 1),
        (0, 1),
        (0, 1),
        (1, 1),
    ]);
    let mut r = BitReader::new(&data);
    let set = read(&mut r, 1, &[reference()], false, 16).unwrap();
    assert_eq!(deltas(&set), (vec![-1], vec![1, 2]));
    let used: Vec<bool> = set.positive.iter().map(|e| e.used_by_curr_pic).collect();
    assert_eq!(used, [false, true]);
}

#[test]
fn a_slice_names_the_set_it_predicts_from() {
    // In a slice header (index 2 of two sets), delta_idx_minus1 1 picks set 0.
    let sets = [reference(), ShortTermRps::default()];
    let data = pack(&[(1, 1), ue(1), (1, 1), ue(0), (0b1111, 4)]);
    let mut r = BitReader::new(&data);
    let set = read(&mut r, 2, &sets, true, 16).unwrap();
    assert_eq!(deltas(&set), (vec![-1, -2, -4], vec![1]));
    assert_eq!(
        set.inter_ref_pic_set_prediction.unwrap().delta_idx_minus1,
        1
    );
    // delta_idx_minus1 2 would name a set before the first.
    let data = pack(&[(1, 1), ue(2), (1, 1), ue(0), (0b1111, 4)]);
    assert!(read(&mut BitReader::new(&data), 2, &sets, true, 16).is_err());
}

#[test]
fn refuses_sets_larger_than_the_buffer_or_too_far_away() {
    // Three pictures where the buffer holds two more than the current one.
    let data = pack(&[ue(3), ue(0), ue(0), (1, 1), ue(0), (1, 1), ue(0), (1, 1)]);
    assert!(read(&mut BitReader::new(&data), 0, &[], false, 2).is_err());
    assert!(read(&mut BitReader::new(&data), 0, &[], false, 3).is_ok());
    // A predicted set growing to four pictures with room for three.
    let data = pack(&[(1, 1), (1, 1), ue(0), (0b1111, 4)]);
    assert!(read(&mut BitReader::new(&data), 1, &[reference()], false, 3).is_err());
    // Two steps of 2^15 reach −2^16.
    let data = pack(&[ue(2), ue(0), ue(32767), (1, 1), ue(32767), (1, 1)]);
    assert!(read(&mut BitReader::new(&data), 0, &[], false, 16).is_err());
    let data = pack(&[ue(1), ue(0), ue(32768), (1, 1)]);
    assert!(read(&mut BitReader::new(&data), 0, &[], false, 16).is_err());
}
