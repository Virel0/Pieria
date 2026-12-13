use super::*;

#[test]
fn transitions_stay_within_the_states() {
    assert!(TRANS_LPS.iter().all(|&s| s < 64));
    // From state 0 an LPS stays at 0 (and flips the MPS); 63 is the terminate state's alone.
    assert_eq!(TRANS_LPS[0], 0);
    assert_eq!(TRANS_LPS[63], 63);
    // Each row of rangeTabLPS shrinks as the state rises, and widens with the range.
    for (p, row) in RANGE_LPS.iter().enumerate().take(63) {
        assert!(row.windows(2).all(|w| w[0] <= w[1]), "row {p}");
        assert!(RANGE_LPS[p + 1][0] <= row[0], "row {p}");
    }
}

#[test]
fn init_tables_cover_every_frame_context_once() {
    for table in [
        &init::INIT_I,
        &init::INIT_P0,
        &init_b::INIT_P1,
        &init_b::INIT_P2,
    ] {
        // The end-of-slice context (276) has no initialisation value; fields' are unused.
        assert_eq!(table[276], (0, 0));
        assert!(table[277..399].iter().all(|&v| v == (0, 0)));
        assert!(table[60..70].iter().all(|&v| v != (0, 0)));
    }
    // Contexts 60 to 69 are the same for every slice type.
    assert_eq!(init::INIT_I[60..70], init::INIT_P0[60..70]);
    assert_eq!(init_b::INIT_P1[60..70], init_b::INIT_P2[60..70]);
}

#[test]
fn bypass_and_terminate_read_bits_as_9_3_3_2_says() {
    // An offset of 0: every bypass bin is 0, and the terminate bin is not the end.
    let data = [0u8; 8];
    let bits = crate::bits::Bits::new(&data, 0);
    let mut c = Cabac {
        bits,
        range: 510,
        offset: 0,
        ctx: [0; CONTEXTS],
        last_qp_delta: false,
    };
    c.start().unwrap();
    assert_eq!(c.bypass(), 0);
    assert!(!c.terminate());
    // An offset of 509 ends a slice at once.
    let data = [0xFE, 0x80, 0, 0];
    let mut c = Cabac {
        bits: crate::bits::Bits::new(&data, 0),
        range: 510,
        offset: 0,
        ctx: [0; CONTEXTS],
        last_qp_delta: false,
    };
    c.start().unwrap();
    assert!(c.terminate());
    // 510 and 511 are not offsets a slice may start with.
    let data = [0xFF, 0x80];
    let mut c = Cabac {
        bits: crate::bits::Bits::new(&data, 0),
        range: 510,
        offset: 0,
        ctx: [0; CONTEXTS],
        last_qp_delta: false,
    };
    assert!(c.start().is_err());
}
