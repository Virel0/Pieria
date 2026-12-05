use super::*;
use crate::test_bits::pack;

/// An AC-3 frame header: the sync word, a zero CRC, then the fields after it.
fn frame(fields: &[(u64, u32)]) -> Vec<u8> {
    let mut f = vec![(u64::from(SYNC_WORD), 16), (0, 16)];
    f.extend_from_slice(fields);
    pack(&f)
}

fn ac3(data: &[u8]) -> Ac3Frame {
    match parse_syncframe(data).unwrap() {
        SyncFrame::Ac3(f) => f,
        SyncFrame::Eac3(f) => panic!("E-AC-3: {f:?}"),
    }
}

#[test]
fn reads_a_5_1_frame() {
    // 48 kHz, code 28 (384 kbit/s), bsid 8, main audio, 3/2 with both mix levels, LFE.
    let f = ac3(&frame(&[
        (0, 2),
        (28, 6),
        (8, 5),
        (0, 3),
        (7, 3),
        (0, 2),
        (0, 2),
        (1, 1),
    ]));
    assert_eq!((f.sample_rate, f.bit_rate, f.size), (48_000, 384, 1536));
    assert_eq!((f.bsid, f.bsmod, f.acmod, f.lfe), (8, 0, 7, true));
    assert_eq!(channel_count(f.locations()), 6);
}

#[test]
fn sizes_frames_as_table_4_13_does() {
    // 44.1 kHz at 448 kbit/s: 975 words, and 976 for the odd code.
    let f = ac3(&frame(&[(1, 2), (30, 6), (8, 5), (0, 3), (1, 3), (0, 1)]));
    assert_eq!(f.size, 1950);
    let f = ac3(&frame(&[(1, 2), (31, 6), (8, 5), (0, 3), (1, 3), (0, 1)]));
    assert_eq!(f.size, 1952);
    // 32 kHz at 32 kbit/s: 96 words.
    let f = ac3(&frame(&[(2, 2), (0, 6), (8, 5), (0, 3), (1, 3), (0, 1)]));
    assert_eq!((f.sample_rate, f.size), (32_000, 192));
}

#[test]
fn steps_over_each_modes_mix_fields() {
    // 2/0 has dsurmod; 2/1 a surround mix level; 1/0 none. LFE comes right after.
    for (acmod, extra) in [(2, 2), (4, 2), (1, 0), (5, 4)] {
        let f = ac3(&frame(&[
            (0, 2),
            (8, 6),
            (8, 5),
            (2, 3),
            (acmod, 3),
            (0, extra),
            (1, 1),
        ]));
        assert_eq!(
            (f.acmod, f.bsmod, f.lfe),
            (acmod as u8, 2, true),
            "acmod {acmod}"
        );
    }
}

#[test]
fn refuses_what_it_cant_read() {
    let ok = [(0, 2), (28, 6), (8, 5), (0, 3), (2, 3), (0, 2), (0, 1)];
    assert!(parse_syncframe(&frame(&ok)[..5]).is_err(), "short");
    let mut no_sync = frame(&ok);
    no_sync[0] = 0;
    assert!(parse_syncframe(&no_sync).is_err());
    let reserved_rate = frame(&[(3, 2), (28, 6), (8, 5), (0, 3), (2, 3), (0, 3)]);
    assert!(matches!(
        parse_syncframe(&reserved_rate),
        Err(Error::Unsupported { .. })
    ));
    let past_the_table = frame(&[(0, 2), (38, 6), (8, 5), (0, 3), (2, 3), (0, 3)]);
    assert!(parse_syncframe(&past_the_table).is_err());
    let muted = frame(&[(0, 2), (28, 6), (9, 5), (0, 3), (2, 3), (0, 3)]);
    assert!(matches!(
        parse_syncframe(&muted),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn reads_a_dac3_box() {
    // 48 kHz, bsid 8, main audio, 3/2 with LFE, 384 kbit/s.
    let c = parse_dac3(&pack(&[
        (0, 2),
        (8, 5),
        (0, 3),
        (7, 3),
        (1, 1),
        (14, 5),
        (0, 5),
    ]))
    .unwrap();
    assert_eq!(
        (c.sample_rate, c.bsid, c.acmod, c.lfe, c.bit_rate),
        (48_000, 8, 7, true, 384)
    );
    assert_eq!(channel_count(c.locations()), 6);
    assert!(parse_dac3(&[0x10, 0x3D]).is_err(), "short");
}

#[test]
fn counts_channels_with_pairs_twice() {
    let counts: Vec<_> = (0..8).map(|m| channel_count(locations(m, false))).collect();
    assert_eq!(counts, [2, 1, 2, 3, 3, 4, 4, 5]);
    let seven_one = locations(7, true) | location::LRS_RRS;
    assert_eq!(channel_count(seven_one), 8);
    assert_eq!(
        channel_count(seven_one | location::LTS_RTS | location::VHC),
        11
    );
}
