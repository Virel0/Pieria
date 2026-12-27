use super::*;

/// A Baseline record: 4-byte lengths, one SPS, one PPS, nothing after.
fn baseline() -> Vec<u8> {
    vec![
        1, 66, 0xC0, 30, 0xFF, 0xE1, 0, 4, 0x67, 66, 0xC0, 30, 1, 0, 2, 0x68, 0xCE,
    ]
}

#[test]
fn reads_an_h264_record_with_and_without_the_high_profile_fields() {
    let c = parse_avc_config(&baseline()).unwrap();
    assert_eq!(
        (
            c.profile_idc,
            c.constraint_flags,
            c.level_idc,
            c.nal_length_size
        ),
        (66, 0xC0, 30, 4)
    );
    assert_eq!(
        (c.sps, c.pps),
        (vec![vec![0x67, 66, 0xC0, 30]], vec![vec![0x68, 0xCE]])
    );
    assert_eq!(c.chroma_and_depths, None);
    // A High 4:2:2 10-bit record's four extra bytes, with no further units.
    let high = [baseline(), vec![0xFE, 0xFA, 0xFA, 0]].concat();
    assert_eq!(
        parse_avc_config(&high).unwrap().chroma_and_depths,
        Some((2, 10, 10))
    );
}

#[test]
fn refuses_an_h264_record_it_cant_trust() {
    let mut v2 = baseline();
    v2[0] = 2;
    assert!(matches!(
        parse_avc_config(&v2),
        Err(Error::Unsupported { .. })
    ));
    let cut = baseline();
    assert!(matches!(
        parse_avc_config(&cut[..cut.len() - 1]),
        Err(Error::Truncated { .. })
    ));
    let mut many = baseline();
    many[5] = 0xFF; // 31 SPS in a 17-byte record
    assert!(parse_avc_config(&many).is_err());
}

/// An HEVC record with one SPS array and one PPS array.
fn hevc() -> Vec<u8> {
    let mut r = vec![1];
    r.extend_from_slice(&[0x01, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 0x5D]);
    r.extend_from_slice(&[0xF0, 0, 0xFC, 0xFD, 0xFA, 0xFA, 0, 0, 0b0001_1111, 2]);
    r.extend_from_slice(&[0xA1, 0, 1, 0, 3, 0x42, 0x01, 0x01]);
    r.extend_from_slice(&[0x22, 0, 1, 0, 2, 0x44, 0x01]);
    r
}

#[test]
fn reads_an_hevc_record_and_its_arrays() {
    let c = parse_hevc_config(&hevc()).unwrap();
    assert_eq!(c.profile_tier_level[0], 0x01);
    assert_eq!(
        c.profile_tier_level[11], 0x5D,
        "the level, last of the twelve"
    );
    assert_eq!(
        (c.chroma_format_idc, c.bit_depth_luma, c.bit_depth_chroma),
        (1, 10, 10)
    );
    assert_eq!((c.temporal_layers, c.nal_length_size), (3, 4));
    assert_eq!(c.arrays.len(), 2);
    assert_eq!((c.arrays[0].nal_type, c.arrays[0].flag), (33, true));
    assert_eq!((c.arrays[1].nal_type, c.arrays[1].flag), (34, false));
    assert_eq!(c.units(33).collect::<Vec<_>>(), [&[0x42, 0x01, 0x01][..]]);
    assert_eq!(c.units(32).count(), 0);
}

#[test]
fn refuses_an_hevc_record_cut_short_or_claiming_too_much() {
    let whole = hevc();
    for len in [0, 10, 22, whole.len() - 1] {
        assert!(parse_hevc_config(&whole[..len]).is_err(), "cut at {len}");
    }
    let mut lying = hevc();
    lying[25] = 0xFF; // the first array claims 65,281 units
    assert!(parse_hevc_config(&lying).is_err());
}

#[test]
fn writes_the_record_ffmpeg_wrote_for_the_same_parameter_sets() {
    // ffmpeg's avcC for an x264 High stream copied from AVI into MP4, and its two sets.
    let written: Vec<u8> = (0..45)
        .map(|i| {
            u8::from_str_radix(
                &"0164000affe100186764000aacd9447b011000000300100000030320f122596001000668ebe3cb22c0fdf8f800"[2 * i..2 * i + 2],
                16,
            )
            .unwrap()
        })
        .collect();
    let c = parse_avc_config(&written).unwrap();
    assert_eq!(write_avc_config(&c.sps[0], &c.pps[0]).unwrap(), written);
    assert_eq!(
        write_avc_config(&[0x67, 66, 0xC0, 30], &[0x68, 0xCE]).unwrap(),
        baseline()
    );
    assert!(write_avc_config(&[0x67, 66], &[0x68]).is_err());
    assert!(write_avc_config(&[0x67, 66, 0, 30], &vec![0; 70_000]).is_err());
}

#[test]
fn a_record_holds_every_set_given() {
    let sps = [0x67, 66, 0xC0, 30, 0xD9];
    let (a, b) = ([0x68, 0xCE], [0x68, 0x4F, 0x20]);
    let record = write_avc_config_of(&[&sps], &[&a, &b]).unwrap();
    let read = parse_avc_config(&record).unwrap();
    assert_eq!(read.sps, [sps.to_vec()]);
    assert_eq!(read.pps, [a.to_vec(), b.to_vec()]);
    assert!(write_avc_config_of(&[&sps], &[]).is_err());
    assert!(write_avc_config_of(&[], &[&a]).is_err());
    assert!(write_avc_config_of(&[&sps[..]; 32], &[&a]).is_err());
    let none: [&[&[u8]]; 3] = [&[], &[], &[]];
    assert!(write_hevc_config_of(none, &Limits::default()).is_err());
}
