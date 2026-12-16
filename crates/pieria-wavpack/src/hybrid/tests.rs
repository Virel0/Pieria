use super::*;

#[test]
fn logarithms_follow_the_measured_values() {
    // Measured through crafted blocks (`docs/observations/wavpack-hybrid.md`): below 512 the
    // table on the bits below the top one; above, rounded by adding the magnitude over 512.
    for (magnitude, log) in [
        (0, 0),
        (1, 256),
        (8, 1024),
        (100, 1957),
        (511, 2559),
        (513, 2561),
        (515, 2563),
        (1003, 2809),
        (2047, 3072),
        (3002, 3213),
        (3003, 3214),
        (6004, 3469),
        (6005, 3470),
        (12010, 3726),
        (30007, 4064),
    ] {
        assert_eq!(log2(magnitude), log, "{magnitude}");
    }
}

#[test]
fn wide_exponents_agree_with_the_16_bit_ones() {
    for log in [
        0i16, 0x100, 0x5A5, 0x900, 0xF77, -0xF77, 0x1FFF, 0x2000, -0x2000,
    ] {
        assert_eq!(exp2(i32::from(log)), crate::setup::exp2s(log), "{log:#x}");
    }
    assert_eq!(exp2(0x2_0000), i32::MIN);
}

/// The first limits of a block whose profile holds `words`.
fn limits(words: &[u16], flags: u32, stereo: bool) -> [u32; 2] {
    let data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut hybrid = Hybrid::new(&data, flags, stereo);
    hybrid.next_sample();
    hybrid.limit
}

#[test]
fn limits_follow_the_slow_level_less_the_bitrate() {
    // Widest ranges left whole, measured with crafted blocks: a slow level word of 0x1400 and
    // no bitrate leave 256; each 256th of a bit more halves it.
    let by_level = flag::HYBRID_BITRATE;
    assert_eq!(limits(&[0x1400, 0], by_level, false)[0], 256);
    assert_eq!(limits(&[0x1400, 0x100], by_level, false)[0], 128);
    assert_eq!(limits(&[0x1400, 0x400], by_level, false)[0], 16);
    assert_eq!(limits(&[0x1300, 0], by_level, false)[0], 16);
    assert_eq!(limits(&[0x1500, 0], by_level, false)[0], 65_536);
    // A bitrate past the level leaves no limit: the residual is sent whole.
    assert_eq!(limits(&[0x1000, 0x200], by_level, false)[0], 0);
    // Without flag bit 9 the bitrate word is the limit's logarithm.
    assert_eq!(limits(&[0x900], 0, false)[0], 256);
}

#[test]
fn balance_shares_the_bitrate_between_the_channels() {
    let balanced = flag::HYBRID_BITRATE | flag::HYBRID_BALANCE;
    // Levels of 2^19 and 2^18 (as logarithms 0x1400 and 0x1300), 2 bits a sample: 4 and 4
    // bits under the levels; the balance word moves one bit from the left to the right.
    assert_eq!(
        limits(&[0x1400, 0x1300, 0x200, 0], balanced, true),
        [16, 16]
    );
    assert_eq!(
        limits(&[0x1400, 0x1300, 0x200, 0x100], balanced, true),
        [22, 11]
    );
    assert_eq!(
        limits(&[0x1400, 0x1300, 0x200, 0x200], balanced, true),
        [32, 8]
    );
    // A balance past the bitrate gives one channel all of it.
    assert_eq!(
        limits(&[0x1300, 0x1400, 0x200, 0x100], balanced, true),
        [16, 16]
    );
    // Without flag bit 10 each channel has its own bitrate word.
    let own = flag::HYBRID_BITRATE;
    assert_eq!(limits(&[0x1400, 0x1300, 0x200, 0x100], own, true), [64, 8]);
}

#[test]
fn slow_levels_fall_by_a_256th_and_rise_by_the_logarithm() {
    let mut hybrid = Hybrid::new(&[0x00, 0x11, 0, 0], flag::HYBRID_BITRATE, false);
    assert_eq!(hybrid.slow[0], 65_536);
    hybrid.heard(0, 0);
    assert_eq!(hybrid.slow[0], 65_536 - 256);
    hybrid.heard(0, 100);
    assert_eq!(hybrid.slow[0], 65_280 - 255 + 1957);
}

#[test]
fn samples_of_a_run_of_zeros_leave_the_bitrate_where_it_was() {
    // A step of 2^15 a sample (logarithm 0x1000): half a 256th of a bit.
    let mut hybrid = Hybrid::new(
        &[0x00, 0x14, 0x00, 0x00, 0x00, 0x10],
        flag::HYBRID_BITRATE,
        false,
    );
    hybrid.next_sample();
    hybrid.next_sample();
    assert_eq!(hybrid.bitrate[0], 1 << 16);
    hybrid.zero_run_sample();
    assert_eq!(hybrid.bitrate[0], 1 << 15);
}

#[test]
fn logarithms_without_branches_match_them_with() {
    // The top 9 bits found by shifting up or down, and 0 apart, as first written.
    let branching = |magnitude: u32| {
        if magnitude == 0 {
            return 0;
        }
        let v = u64::from(magnitude) + u64::from(magnitude >> 9);
        let length = 64 - v.leading_zeros();
        let top = if length <= 9 {
            v << (9 - length)
        } else {
            v >> (length - 9)
        };
        let fraction = log_table()[(top - 256) as usize];
        (length << 8) as i32 + i32::from(fraction)
    };
    let edges = (0..32).flat_map(|b| [1u32 << b, (1u32 << b) - 1, (1u32 << b) + 1]);
    for magnitude in (0..1 << 20).chain(edges).chain([u32::MAX, u32::MAX - 511]) {
        assert_eq!(log2(magnitude), branching(magnitude), "{magnitude}");
    }
}
