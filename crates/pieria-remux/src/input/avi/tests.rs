#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

#[test]
fn frames_whose_times_never_come_fail_the_copy_rather_than_pile_up() {
    let mut held = Held {
        frames: VecDeque::new(),
        times: DecodeTimes::at_file_start(2, 1, 1),
        scale: 1,
        skip_before: None,
    };
    let mut out = Vec::new();
    let mut each = |p: Packet| {
        out.push(p);
        Ok(ControlFlow::Continue(()))
    };
    for decode in 0..=MOST_HELD as u64 {
        held.frames.push_back(Waiting {
            decode,
            pts: None,
            keyframe: false,
            data: Vec::new(),
        });
        let r = held.send(Vec::new(), &mut each);
        assert_eq!(r.is_err(), decode == MOST_HELD as u64);
    }
    assert!(out.is_empty());
}

/// Hex as bytes.
fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

#[test]
fn an_hevc_record_takes_the_sequence_parameter_set_its_picture_one_names() {
    // x265's VPS and SPS (ID 0) from hevc-mp3.avi, then the same SPS rewritten with ID 1, and its
    // PPS rewritten to name SPS 1: the record must hold SPS 1, not the first SPS.
    let vps = hex("40010c01ffff01600000030090000003000003001e959409");
    let sps0 =
        hex("42010101600000030090000003000003001ea020831659596e4caf016808000003000800000300c840");
    let sps1 =
        hex("42010101600000030090000003000003001e480820c596565b932bc05a020000030002000003003210");
    let pps1 = hex("4401a05cf42240");
    let sets: Vec<u8> = [&vps, &sps0, &sps1, &pps1]
        .iter()
        .flat_map(|u| [vec![0, 0, 0, 1], u.to_vec()].concat())
        .collect();
    let limits = Limits::default();
    let record = hevc_record(&sets, &limits).unwrap();
    assert_eq!(
        record,
        config::write_hevc_config(&vps, &sps1, &pps1, &limits).unwrap()
    );
    // Without the set it names, there's no record.
    let without: Vec<u8> = [&vps, &sps0, &pps1]
        .iter()
        .flat_map(|u| [vec![0, 0, 0, 1], u.to_vec()].concat())
        .collect();
    assert!(hevc_record(&without, &limits).is_err());
}
