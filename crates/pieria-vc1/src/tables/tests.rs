use super::*;
use crate::bits::Bits;

/// Every code of a table reads back as its symbol.
fn round_trip<C: Copy + Into<u32>>(vlc: &Vlc, codes: &[C], lens: &[u8]) {
    for (symbol, (&code, &len)) in codes.iter().zip(lens).enumerate() {
        let word = u64::from(code.into()) << (64 - u32::from(len));
        let bytes = word.to_be_bytes();
        let mut bits = Bits::new(&bytes, 0);
        assert_eq!(vlc.read(&mut bits), Some(symbol as u32));
        assert_eq!(bits.position(), usize::from(len));
    }
}

#[test]
fn code_tables_read_their_own_codes() {
    let t = &*TABLES;
    round_trip(&t.cbpcy_i, &cbp::CBPCY_I_CODES, &cbp::CBPCY_I_LENS);
    round_trip(&t.cbpcy_p[2], &cbp::CBPCY_P2_CODES, &cbp::CBPCY_P2_LENS);
    round_trip(
        &t.cbpcy_interlace[7],
        &cbp::CBPCY_INTERLACE7_CODES,
        &cbp::CBPCY_INTERLACE7_LENS,
    );
    round_trip(&t.dc[2], &dc::DC_HIGH_LUMA_CODES, &dc::DC_HIGH_LUMA_LENS);
    round_trip(&t.dc[1], &dc::DC_LOW_CHROMA_CODES, &dc::DC_LOW_CHROMA_LENS);
    round_trip(&t.mv_diff[3], &mv::MV_DIFF3_CODES, &mv::MV_DIFF3_LENS);
    round_trip(
        &t.mv_two_ref[5],
        &mv_two1::MV_TWO_REF5_CODES,
        &mv_two1::MV_TWO_REF5_LENS,
    );
    round_trip(
        &t.intra[0].vlc,
        &high_rate_intra::CODES,
        &high_rate_intra::LENS,
    );
    round_trip(
        &t.inter[3].vlc,
        &mid_rate_inter::CODES,
        &mid_rate_inter::LENS,
    );
}

#[test]
fn coding_sets_follow_the_quantizer_index() {
    let t = &*TABLES;
    assert_eq!(
        t.coding_set(true, 0, 8).runs.len(),
        high_rate_intra::RUNS.len()
    );
    assert_eq!(
        t.coding_set(true, 0, 9).runs.len(),
        low_motion_intra::RUNS.len()
    );
    assert_eq!(
        t.coding_set(false, 1, 9).runs.len(),
        high_motion_inter::RUNS.len()
    );
    assert_eq!(
        t.coding_set(false, 2, 1).runs.len(),
        mid_rate_inter::RUNS.len()
    );
    for set in t.intra.iter().chain(&t.inter) {
        assert_eq!(set.runs.len(), set.levels.len());
        assert!(set.start_of_last < set.escape);
    }
}

#[test]
fn transform_type_codes_read() {
    let t = &*TABLES;
    // Table 54: 10100b is 8 × 8 for the macroblock; table 64: 1011b is 8 × 4, top.
    let mut bits = Bits::new(&[0b1010_0000], 0);
    let row = small::TTMB_ROWS[t.ttmb[0].read(&mut bits).unwrap() as usize];
    assert_eq!(
        (row.transform, row.macroblock),
        (small::Transform::T8x8, true)
    );
    let mut bits = Bits::new(&[0b1011_0000], 0);
    let row = small::TTMB_ROWS[t.ttblk[2].read(&mut bits).unwrap() as usize];
    assert_eq!((row.transform, row.pattern), (small::Transform::T8x4, 2));
    // Table 66: 10111b is pattern 7.
    let mut bits = Bits::new(&[0b1011_1000], 0);
    assert_eq!(t.subblkpat[1].read(&mut bits), Some(6));
}
