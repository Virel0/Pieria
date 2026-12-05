use super::*;
use crate::test_bits::pack;

/// 5.1.4: the 5.1 speakers and four top speakers.
const FIVE_ONE_FOUR: u32 = channel::C
    | channel::L
    | channel::R
    | channel::LS
    | channel::RS
    | channel::LFE1
    | channel::LTF
    | channel::RTF
    | channel::LTR
    | channel::RTR;

#[test]
fn reads_a_udts_box() {
    // Profile 2 (dtsx), 512 samples, 8192-byte payloads, one presentation of 5.1.4 at 48 kHz,
    // stream 0, no expansion box, no ID tag.
    let body = pack(&[
        (0, 6),
        (0, 2),
        (2, 3),
        (0, 5),
        (u64::from(FIVE_ONE_FOUR), 32),
        (1, 1),
        (0, 2),
        (0, 3),
        (0, 3),
        (0, 1),
        (0, 1),
    ]);
    let c = parse_udts(&body).unwrap();
    assert_eq!(
        (c.decoder_profile, c.frame_duration, c.max_payload),
        (2, 512, Some(8192))
    );
    let l = c.layout.unwrap();
    assert_eq!(
        (l.presentations, l.channel_mask, l.sample_rate),
        (1, FIVE_ONE_FOUR, 48_000)
    );
    assert_eq!(
        (l.channel_mask.count_ones(), l.representation_type),
        (10, 0)
    );
}

#[test]
fn reads_objects_at_96_khz_and_reserved_payloads() {
    // Profile 3 (dtsy), 1024 samples, a reserved payload code, three presentations of 3D
    // objects (no channel mask) at 44.1 kHz times 2.
    let body = pack(&[
        (1, 6),
        (1, 2),
        (7, 3),
        (2, 5),
        (0, 32),
        (0, 1),
        (1, 2),
        (6, 3),
        (1, 3),
        (0, 1),
        (0, 3),
    ]);
    let c = parse_udts(&body).unwrap();
    assert_eq!(
        (c.decoder_profile, c.frame_duration, c.max_payload),
        (3, 1024, None)
    );
    let l = c.layout.unwrap();
    assert_eq!(
        (l.presentations, l.sample_rate, l.representation_type),
        (3, 88_200, 6)
    );
    assert_eq!(c.stream_index, 1);
    assert!(parse_udts(&body[..6]).is_err());
}

#[test]
fn reads_both_forms_of_the_transport_stream_descriptor() {
    let short = pack(&[(0x21, 8), (0, 6), (2, 2), (3, 3), (0, 1), (0, 1), (0, 3)]);
    let c = parse_ts_descriptor(&short).unwrap();
    assert_eq!(
        (c.decoder_profile, c.frame_duration, c.max_payload),
        (2, 2048, Some(16_384))
    );
    assert_eq!(c.layout, None);

    let long = pack(&[
        (0x21, 8),
        (0, 6),
        (0, 2),
        (2, 3),
        (0, 1),
        (1, 1),
        (0, 3),
        (0, 5),
        (u64::from(FIVE_ONE_FOUR), 32),
        (1, 1),
        (0, 2),
        (0, 3),
        (0, 1),
    ]);
    let l = parse_ts_descriptor(&long).unwrap().layout.unwrap();
    assert_eq!((l.channel_mask, l.sample_rate), (FIVE_ONE_FOUR, 48_000));
    assert!(
        parse_ts_descriptor(&[0x20, 0, 0]).is_err(),
        "another extension tag"
    );
}

#[test]
fn reads_a_channel_mix_sync_frame() {
    // A 32-byte table of contents; a plain channel mix; 512 times 2 clock periods at 48 kHz;
    // no time stamp; samples at twice the clock rate.
    let frame = pack(&[
        (u64::from(SYNC), 32),
        (0, 1),
        (31, 5),
        (1, 1),
        (0, 2),
        (1, 3),
        (2, 2),
        (0, 1),
        (1, 2),
    ]);
    let f = parse_frame(&frame).unwrap();
    assert_eq!((f.sync, f.toc_size), (true, 32));
    let s = f.stream.unwrap();
    assert_eq!((s.channel_mix_only, s.version), (true, (2, 0)));
    assert_eq!(
        (s.frame_duration, s.clock_rate, s.sample_rate),
        (1024, 48_000, 96_000)
    );
    assert_eq!(s.samples(), 2048);
}

#[test]
fn reads_an_object_sync_frame_with_a_version_and_time_stamp() {
    // A 33-byte table of contents (second width); version 3.2 in the short form; 480 periods at
    // 44.1 kHz; a 36-bit time stamp.
    let frame = pack(&[
        (u64::from(SYNC), 32),
        (0b10, 2),
        (0, 8),
        (0, 1),
        (1, 1),
        (0b001_010, 6),
        (1, 2),
        (0, 3),
        (1, 2),
        (1, 1),
        (0xF_FFFF_FFFF, 36),
        (0, 2),
    ]);
    let s = parse_frame(&frame).unwrap().stream.unwrap();
    assert_eq!((s.channel_mix_only, s.version), (false, (3, 2)));
    assert_eq!(
        (s.frame_duration, s.sample_rate, s.samples()),
        (480, 44_100, 480)
    );
}

#[test]
fn sizes_tables_of_contents_with_each_width() {
    // The largest of each width: 32, 288, 1312 and 5408 bytes (6.4.4.3).
    for (prefix, width, size) in [
        ((0, 1), 5, 32),
        ((0b10, 2), 8, 288),
        ((0b110, 3), 10, 1312),
        ((0b111, 3), 12, 5408),
    ] {
        let frame = pack(&[(u64::from(NON_SYNC), 32), prefix, ((1 << width) - 1, width)]);
        let f = parse_frame(&frame).unwrap();
        assert_eq!((f.sync, f.toc_size, f.stream), (false, size, None));
    }
}

#[test]
fn refuses_what_the_specification_reserves() {
    let with = |base: u64, clock: u64| {
        pack(&[
            (u64::from(SYNC), 32),
            (0, 1),
            (31, 5),
            (1, 1),
            (base, 2),
            (0, 3),
            (clock, 2),
            (0, 3),
        ])
    };
    assert!(parse_frame(&with(0, 2)).is_ok());
    assert!(parse_frame(&with(3, 2)).is_err(), "base duration 3");
    assert!(parse_frame(&with(0, 3)).is_err(), "clock rate 3");
    assert!(
        parse_frame(&[0x7F, 0xFE, 0x80, 0x01, 0, 0]).is_err(),
        "a DTS core"
    );
    let whole = with(0, 2);
    for n in 0..whole.len() - 1 {
        assert!(parse_frame(&whole[..n]).is_err(), "cut at {n}");
    }
}
