use super::*;

#[test]
fn a_written_page_reads_back() {
    let page = write_page(2, Some(4410), 0x1234_5678, 0, &[3, 2], b"abcde");
    assert_eq!(page_len(&page).unwrap(), 27 + 2 + 5);
    let p = parse_page(&page).unwrap();
    assert_eq!((p.continued, p.first, p.last), (false, true, false));
    assert_eq!(
        (p.granule, p.serial, p.sequence),
        (Some(4410), 0x1234_5678, 0)
    );
    assert_eq!((p.lacing, p.body), (&[3u8, 2][..], &b"abcde"[..]));
    assert_eq!((p.len(), p.packets_ending()), (34, 2));
}

#[test]
fn a_granule_of_all_ones_is_none() {
    let page = write_page(1 | 4, None, 7, 3, &[255], &[0; 255]);
    let p = parse_page(&page).unwrap();
    assert_eq!(
        (p.granule, p.continued, p.last, p.packets_ending()),
        (None, true, true, 0)
    );
}

#[test]
fn a_page_with_any_byte_changed_fails_its_crc() {
    let page = write_page(0, Some(1), 7, 3, &[4], b"data");
    for i in (0..page.len()).filter(|i| !(22..26).contains(i) && *i != 4 && *i != 26) {
        let mut damaged = page.clone();
        damaged[i] ^= 0x10;
        assert!(parse_page(&damaged).is_err(), "byte {i}");
    }
}

#[test]
fn the_crc_matches_a_page_ffmpeg_wrote() {
    // The first page of a Vorbis file ffmpeg wrote: its identification header.
    let page = [
        0x4f, 0x67, 0x67, 0x53, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x34, 0x33, 0x8e, 0x86, 0x01, 0x1e, 0x01, 0x76,
        0x6f, 0x72, 0x62, 0x69, 0x73, 0x00, 0x00, 0x00, 0x00, 0x02, 0x44, 0xac, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xbb, 0x01,
    ];
    let p = parse_page(&page).unwrap();
    assert_eq!((p.first, p.granule, p.body.len()), (true, Some(0), 30));
}

#[test]
fn short_or_foreign_data_is_refused() {
    let page = write_page(0, Some(1), 7, 3, &[4], b"data");
    for len in 0..page.len() {
        assert!(
            matches!(parse_page(&page[..len]), Err(Error::Truncated { .. })),
            "{len}"
        );
    }
    let mut other = page.clone();
    other[0] = b'o';
    assert!(matches!(parse_page(&other), Err(Error::Invalid { .. })));
    let mut version = page.clone();
    version[4] = 1;
    assert!(matches!(page_len(&version), Err(Error::Unsupported { .. })));
}
