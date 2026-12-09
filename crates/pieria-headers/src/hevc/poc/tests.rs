use super::*;
use crate::hevc::build::{SpsSpec, header, sps_with};
use crate::hevc::unit::NalHeader;

/// A picture of type `nal_type` on sub-layer `tid` with LSB `lsb`.
fn pic(nal_type: u8, tid: u8, lsb: u32) -> SliceHeader {
    let mut s = header(nal_type, lsb);
    s.nal.temporal_id = tid;
    s
}

#[test]
fn counts_wrap_by_their_lsbs() {
    // MaxPicOrderCntLsb 16 (log2 minus4 0).
    let sps = SpsSpec {
        lsb_minus4: 0,
        ..sps_with(4, 2, 0)
    }
    .read()
    .unwrap();
    let mut c = PicOrderCntState::new();
    assert_eq!(c.next(&sps, &pic(NalHeader::IDR_W_RADL, 0, 0), true), Ok(0));
    assert_eq!(c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 6), false), Ok(6));
    assert_eq!(c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 12), false), Ok(12));
    // 2 after 12 is at least half the range back: the MSB goes up by 16 (8-1).
    assert_eq!(c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 2), false), Ok(18));
    // 15 after 2 is more than half the range on: the MSB goes back down.
    assert_eq!(c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 15), false), Ok(15));
    // 14 after 0 would be the same: −2.
    let mut fresh = PicOrderCntState::new();
    fresh
        .next(&sps, &pic(NalHeader::IDR_W_RADL, 0, 0), true)
        .unwrap();
    assert_eq!(
        fresh.next(&sps, &pic(NalHeader::TRAIL_R, 0, 14), false),
        Ok(-2)
    );
    // A CRA picture that doesn't start a sequence keeps counting; one that does starts at its
    // LSB.
    assert_eq!(c.next(&sps, &pic(NalHeader::CRA, 0, 3), false), Ok(19));
    assert_eq!(c.next(&sps, &pic(NalHeader::CRA, 0, 3), true), Ok(3));
}

#[test]
fn only_sub_layer_0_references_carry_the_msb_on() {
    let sps = SpsSpec {
        lsb_minus4: 0,
        ..sps_with(4, 2, 0)
    }
    .read()
    .unwrap();
    let mut c = PicOrderCntState::new();
    c.next(&sps, &pic(NalHeader::IDR_W_RADL, 0, 0), true)
        .unwrap();
    c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 6), false).unwrap();
    c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 12), false)
        .unwrap();
    // Neither a RASL, a RADL, a sub-layer non-reference picture nor one of sub-layer 1 becomes
    // prevTid0Pic: each of these counts from 12, 4 being half the range on.
    for (t, tid) in [
        (NalHeader::RASL_R, 0),
        (NalHeader::RADL_R, 0),
        (NalHeader::TRAIL_N, 0),
        (NalHeader::TRAIL_R, 1),
    ] {
        assert_eq!(
            c.next(&sps, &pic(t, tid, 4), false),
            Ok(20),
            "type {t} on {tid}"
        );
    }
    // Had one of them become prevTid0Pic, 10 would count as 26; from 12 it is 10.
    assert_eq!(c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 10), false), Ok(10));
}

#[test]
fn refuses_counts_outside_32_bits() {
    let sps = SpsSpec {
        lsb_minus4: 0,
        ..sps_with(4, 2, 0)
    }
    .read()
    .unwrap();
    let mut c = PicOrderCntState {
        prev: Some((14, i64::from(i32::MAX) - 15)),
    };
    assert!(c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 2), false).is_err());
    // A failed count leaves the state as it was.
    assert_eq!(
        c.next(&sps, &pic(NalHeader::TRAIL_R, 0, 15), false),
        Ok(i32::MAX)
    );
}
