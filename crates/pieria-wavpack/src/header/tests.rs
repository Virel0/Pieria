use super::*;

/// The header of the first block of a stereo 16-bit file at 44.1 kHz from ffmpeg's encoder.
fn first() -> Vec<u8> {
    let mut h = b"wvpk".to_vec();
    h.extend(1000u32.to_le_bytes());
    h.extend(0x410u16.to_le_bytes());
    h.extend([0, 0]);
    h.extend(13_230u32.to_le_bytes());
    h.extend(0u32.to_le_bytes());
    h.extend(4096u32.to_le_bytes());
    h.extend(0x04BC_1831u32.to_le_bytes());
    h.extend(0x0C9D_7FF4u32.to_le_bytes());
    h
}

#[test]
fn reads_the_header_and_its_flags() {
    let h = Header::parse(&first()).unwrap();
    assert_eq!(h.size, 1008);
    assert_eq!(h.total_samples, Some(13_230));
    assert_eq!((h.samples, h.crc), (4096, 0x0C9D_7FF4));
    assert_eq!(h.bytes_per_sample(), 2);
    assert_eq!(h.channels(), 2);
    assert!(!h.mono_data() && !h.float());
    assert!(h.initial() && h.last());
    assert_eq!(h.sample_rate(), Some(44_100));
    assert_eq!(h.shift(), 0);
}

#[test]
fn refuses_other_versions_and_markers() {
    let mut h = first();
    h[8] = 0x01;
    assert!(matches!(Header::parse(&h), Err(Error::Unsupported { .. })));
    let mut h = first();
    h[0] = b'x';
    assert!(matches!(Header::parse(&h), Err(Error::Invalid { .. })));
    assert_eq!(
        Header::parse(&first()[..20]),
        Err(Error::Truncated { at: 20 })
    );
}

#[test]
fn knows_the_observed_rates_and_leaves_15_to_a_sub_block() {
    let mut h = Header::parse(&first()).unwrap();
    for (index, rate) in [(0, 6000), (3, 11_025), (10, 48_000), (14, 192_000)] {
        h.flags = (h.flags & !(15 << 23)) | index << 23;
        assert_eq!(h.sample_rate(), Some(rate));
    }
    h.flags |= 15 << 23;
    assert_eq!(h.sample_rate(), None);
}
