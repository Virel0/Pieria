use super::*;

#[test]
fn downmix_codes_step_half_a_decibel() {
    // Code 61 is 0 dB, each code less 0.5 dB, read from D.11's tables: −3 dB at 55, −6 dB at 49.
    assert_eq!(downmix_coefficient(0x40 | 61).unwrap(), 1.0);
    assert_eq!(downmix_coefficient(0x40 | 55).unwrap(), 23170.0 / 32768.0);
    assert_eq!(downmix_coefficient(55).unwrap(), -23170.0 / 32768.0);
    assert_eq!(downmix_coefficient(0x40).unwrap(), 0.0);
    assert_eq!(downmix_inverse(61).unwrap(), 1.0);
    assert_eq!(downmix_inverse(49).unwrap(), 130762.0 / 65536.0);
    // Past the tables: over 0 dB, and scales under −40 dB, which have no inverse.
    assert!(downmix_coefficient(62).is_err());
    assert!(downmix_inverse(10).is_err());
    assert!(downmix_inverse(0).is_err());
}

#[test]
fn the_core_takes_the_speakers_xxch_names() {
    assert_eq!(core_speakers(9, true, None), [C, L, R, LS, RS, LFE1]);
    // Side surrounds for the core's surrounds, LFE1 apart.
    assert_eq!(
        core_speakers(9, true, Some(0x627)),
        [C, L, R, 0x200, 0x400, LFE1]
    );
    // A mask that doesn't name as many speakers as the core has channels is ignored.
    assert_eq!(core_speakers(8, false, Some(0x7)), [L, R, LS, RS]);
}

#[test]
fn sync_words_are_found_where_their_sizes_say() {
    let mut frame = vec![0u8; 64];
    // An XCH sync word at 16 whose XChFSIZE puts the frame's end 48 bytes on, and a chance one
    // at 8 whose doesn't.
    frame[8..12].copy_from_slice(&XCH_SYNC.to_be_bytes());
    frame[16..20].copy_from_slice(&XCH_SYNC.to_be_bytes());
    frame[20..24].copy_from_slice(&(47u32 << 22).to_be_bytes());
    let fits = |at| xch_fits(&frame, at);
    assert_eq!(find(&frame, 5, XCH_SYNC, fits), Some(16));
    // Only 32-bit boundaries are searched.
    assert_eq!(find(&frame, 17, XCH_SYNC, fits), None);
}

#[test]
fn xxch_headers_check_their_crc() {
    // A header of 12 bytes, its CRC at the end, then one set of 20 bytes. Its 44 bits of fields:
    // nuHeaderSizeXXCh 12, a CRC flag, 16-bit masks, one set of 20 bytes, core mask 0x627.
    let mut data = XXCH_SYNC.to_be_bytes().to_vec();
    let fields: u64 = (11 << 38) | (1 << 37) | (15 << 32) | (19 << 16) | 0x627;
    data.extend_from_slice(&(fields << 4).to_be_bytes()[2..]);
    let crc = crate::xll::crc16(&data[4..10]);
    data.extend_from_slice(&crc.to_be_bytes());
    data.resize(12 + 20, 0);
    let x = xxch(&data, 0).unwrap();
    assert_eq!((x.sets.clone(), x.core_speakers), (vec![(12, 20)], 0x627));
    data[5] ^= 1;
    assert!(matches!(xxch(&data, 0), Err(Error::Invalid { .. })));
}
