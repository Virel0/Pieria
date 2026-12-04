use super::*;

#[test]
fn splits_units_at_three_and_four_byte_start_codes() {
    let stream = [
        0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 0, 1, 0x65, 4,
    ];
    assert_eq!(
        annex_b(&stream),
        [&[0x67, 1, 2][..], &[0x68, 3], &[0x65, 4]]
    );
    assert!(annex_b(&[1, 2, 3]).is_empty(), "no start code, no units");
    assert!(
        annex_b(&[0, 0, 1, 0, 0, 0]).is_empty(),
        "a unit of only zeros is dropped"
    );
}

#[test]
fn takes_out_emulation_prevention_bytes_and_nothing_else() {
    assert_eq!(
        rbsp(&[0x11, 0, 0, 3, 1, 0, 0, 3, 0, 3]),
        [0x11, 0, 0, 1, 0, 0, 0, 3]
    );
    assert_eq!(
        rbsp(&[0, 3, 0, 0, 2]),
        [0, 3, 0, 0, 2],
        "a 03 after one zero stays"
    );
}
