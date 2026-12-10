use super::*;
use crate::bits::Bits;

/// `code` as bytes, followed by `fill` bits (all ones or all zeros) to 32 bits.
fn bytes(code: &str, fill: bool) -> Vec<u8> {
    let mut v = 0u32;
    let mut n = 0;
    for b in code.bytes().filter(|b| *b == b'0' || *b == b'1') {
        v = (v << 1) | u32::from(b == b'1');
        n += 1;
    }
    let rest = 32 - n;
    let v = (v << rest) | if fill { (1u32 << rest) - 1 } else { 0 };
    v.to_be_bytes().to_vec()
}

/// Every code of `codes` decodes to its value and length, whatever follows it.
fn round_trips<T: Copy + Default + PartialEq + std::fmt::Debug>(codes: &[(&str, T)]) {
    let vlc = Vlc::new(codes);
    for &(code, value) in codes {
        let len = code.bytes().filter(|b| *b != b' ').count() as u32;
        for fill in [false, true] {
            let data = bytes(code, fill);
            let got = vlc.peek(&Bits::new(&data));
            assert_eq!(got, Some((value, len)), "code {code}");
        }
    }
}

#[test]
fn every_code_decodes_back() {
    round_trips(&ADDRESS);
    round_trips(&MB_TYPE_I);
    round_trips(&MB_TYPE_P);
    round_trips(&MB_TYPE_B);
    round_trips(&PATTERN_420);
    round_trips(&MOTION_CODE);
    round_trips(&DC_SIZE_LUMA);
    round_trips(&DC_SIZE_CHROMA);
    round_trips(&dct::DCT_ZERO);
    round_trips(&dct::DCT_ONE);
}

#[test]
fn tables_hold_what_annex_b_lists() {
    // Tables B.14 and B.15 each list 111 run and level pairs, End of block and Escape.
    assert_eq!(dct::DCT_ZERO.len(), 113);
    assert_eq!(dct::DCT_ONE.len(), 113);
    // The run and level pairs are the same in both tables, under different codes.
    let mut zero: Vec<_> = dct::DCT_ZERO.iter().map(|c| c.1).collect();
    let mut one: Vec<_> = dct::DCT_ONE.iter().map(|c| c.1).collect();
    zero.sort_by_key(|c| (c.run, c.level));
    one.sort_by_key(|c| (c.run, c.level));
    assert_eq!(zero, one);
    // Every coded block pattern from 0 to 63 has one code.
    let mut patterns: Vec<u8> = PATTERN_420.iter().map(|c| c.1).collect();
    patterns.sort_unstable();
    assert_eq!(patterns, (0..64).collect::<Vec<u8>>());
}

#[test]
fn scans_invert_the_figures() {
    for (scan, figure) in SCAN.iter().zip([&ZIGZAG, &ALTERNATE]) {
        for (place, &n) in figure.iter().enumerate() {
            assert_eq!(usize::from(scan[usize::from(n)]), place);
        }
    }
}

#[test]
fn scans_are_permutations_and_start_as_figures_show() {
    for scan in SCAN {
        let mut sorted = scan;
        sorted.sort_unstable();
        assert_eq!(sorted.to_vec(), (0..64).collect::<Vec<u8>>());
    }
    // Zigzag: (0,0), (0,1), (1,0), (2,0), (1,1), (0,2) as (v, u).
    assert_eq!(SCAN[0][..6], [0, 1, 8, 16, 9, 2]);
    // Alternate: down the first column first.
    assert_eq!(SCAN[1][..5], [0, 8, 16, 24, 1]);
}
