use super::*;
use crate::test_bits::pack;

/// A core frame header's fields after the sync word: a normal 512-sample frame of `size` bytes,
/// then `amode`, `sfreq`, `rate`, the extension flags, `lff`, `crc` and `pcmr`.
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per field a test varies"
)]
fn core(
    size: u64,
    amode: u64,
    sfreq: u64,
    rate: u64,
    ext: (u64, u64),
    lff: u64,
    crc: bool,
    pcmr: u64,
) -> Vec<u8> {
    let mut f = vec![
        (u64::from(CORE_SYNC), 32),
        (1, 1),
        (31, 5),
        (u64::from(crc), 1),
        (15, 7),
        (size - 1, 14),
        (amode, 6),
        (sfreq, 4),
        (rate, 5),
        (0, 5), // FixedBit, DYNF, TIMEF, AUXF, HDCD
        (ext.0, 3),
        (ext.1, 1),
        (1, 1), // ASPF
        (lff, 2),
        (1, 1), // HFLAG
    ];
    if crc {
        f.push((0xBEEF, 16));
    }
    f.extend_from_slice(&[(0, 1), (7, 4), (0, 2), (pcmr, 3), (0, 2), (0, 4)]);
    let mut bytes = pack(&f);
    bytes.resize(usize::try_from(size).unwrap(), 0);
    bytes
}

/// 5.1 at 48 kHz and 768 kbit/s, 24-bit source.
fn five_one() -> Vec<u8> {
    core(1024, 9, 13, 15, (0, 0), 2, false, 6)
}

#[test]
fn reads_a_5_1_core_frame() {
    let c = parse_core(&five_one()).unwrap();
    assert!(c.normal);
    assert_eq!(
        (c.samples, c.size, c.sample_rate, c.bit_rate),
        (512, 1024, 48_000, Some(768))
    );
    assert_eq!((c.amode, c.channels, c.lfe), (9, Some(6), true));
    assert_eq!((c.extension, c.source_bits, c.es), (None, Some(24), false));
    let f = describe(&five_one()).unwrap();
    assert_eq!(
        (f.kind(), f.size(), f.substream),
        (DtsKind::Core, 1024, None)
    );
}

#[test]
fn reads_the_optional_crc_and_each_extension() {
    let c = parse_core(&core(1024, 9, 13, 15, (0, 0), 2, true, 1)).unwrap();
    assert_eq!(
        (c.source_bits, c.es),
        (Some(16), true),
        "PCMR read after the CRC"
    );
    assert_eq!(
        describe(&core(1024, 9, 13, 15, (0, 0), 2, true, 1))
            .unwrap()
            .kind(),
        DtsKind::Es
    );
    let xch = core(1024, 9, 13, 15, (0, 1), 1, false, 0);
    assert_eq!(parse_core(&xch).unwrap().extension, Some(0));
    assert_eq!(describe(&xch).unwrap().kind(), DtsKind::Es);
    let x96 = core(1024, 9, 13, 15, (2, 1), 1, false, 0);
    assert_eq!(describe(&x96).unwrap().kind(), DtsKind::Core96);
    let open = parse_core(&core(1024, 2, 8, 29, (0, 0), 0, false, 2)).unwrap();
    assert_eq!(
        (open.bit_rate, open.sample_rate, open.channels),
        (None, 44_100, Some(2))
    );
    let user = parse_core(&core(1024, 16, 13, 15, (0, 0), 0, false, 0)).unwrap();
    assert_eq!(user.channels, None, "a user-defined arrangement");
}

#[test]
fn refuses_what_the_specification_calls_invalid() {
    let mut no_sync = five_one();
    no_sync[0] = 0;
    assert!(parse_core(&no_sync).is_err());
    assert!(
        parse_core(&core(95, 9, 13, 15, (0, 0), 2, false, 6)).is_err(),
        "FSIZE 94"
    );
    assert!(
        parse_core(&core(1024, 9, 0, 15, (0, 0), 2, false, 6)).is_err(),
        "SFREQ 0"
    );
    assert!(
        parse_core(&core(1024, 9, 13, 25, (0, 0), 2, false, 6)).is_err(),
        "RATE 25"
    );
    assert!(
        parse_core(&core(1024, 9, 13, 15, (0, 0), 3, false, 6)).is_err(),
        "LFF 3"
    );
    let mut few_blocks = five_one();
    few_blocks[4] = 0x80; // FTYPE 1, SHORT 0, CPF 0, and NBLKS's top bit clear
    few_blocks[5] &= 0x03; // NBLKS 0
    assert!(parse_core(&few_blocks).is_err(), "NBLKS 0");
    for n in 0..13 {
        assert!(parse_core(&five_one()[..n]).is_err(), "cut at {n}");
    }
}

#[test]
fn reads_a_ddts_box() {
    // 48 kHz, 1509 kbit/s, 24-bit, 512 samples, construction 17 (dtsl), no core (layout 31),
    // 5.1 as C, L/R, Ls/Rs and LFE1.
    let body = pack(&[
        (48_000, 32),
        (1_509_000, 32),
        (1_509_000, 32),
        (24, 8),
        (0, 2),
        (17, 5),
        (0, 1),
        (31, 6),
        (0, 14),
        (0, 1),
        (0, 3),
        (0x000F, 16),
        (0, 8),
    ]);
    let c = parse_ddts(&body).unwrap();
    assert_eq!(
        (c.sample_rate, c.avg_bit_rate, c.sample_depth),
        (48_000, 1_509_000, 24)
    );
    assert_eq!(
        (c.frame_duration, c.stream_construction, c.core_layout),
        (512, 17, 31)
    );
    assert_eq!(speaker_count(c.channel_layout), 6);
    assert!(parse_ddts(&body[..18]).is_err());
}

#[test]
fn counts_speaker_pairs_twice() {
    use speaker::{C, LFE1, LR, LS_RS, LSR_RSR};
    assert_eq!(speaker_count(C | LR | LS_RS | LFE1), 6);
    assert_eq!(speaker_count(C | LR | LS_RS | LFE1 | LSR_RSR), 8);
    assert_eq!(speaker_count(0xFFFF), 25);
}
