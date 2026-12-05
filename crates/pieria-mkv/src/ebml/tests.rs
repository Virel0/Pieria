use super::*;
use crate::testing::{el, uint as uint_el};

#[test]
fn reads_element_ids_with_their_marker_and_refuses_reserved_ones() {
    assert_eq!(
        element_id(&[0x1A, 0x45, 0xDF, 0xA3], 0),
        Ok((0x1A45_DFA3, 4))
    );
    assert_eq!(element_id(&[0xEC, 0x00], 0), Ok((0xEC, 1)));
    // 0x80 is ChapterDisplay: RFC 9559 made it legal, though its data bits are all zeros.
    assert_eq!(element_id(&[0x80, 0x00], 0), Ok((0x80, 1)));
    for bad in [[0x40, 0x00], [0xFF, 0], [0x7F, 0xFF]] {
        assert!(
            matches!(element_id(&bad, 9), Err(Error::Invalid { at: 9, .. })),
            "{bad:?}"
        );
    }
    assert!(matches!(
        element_id(&[0x08, 1, 2, 3, 4], 0),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(element_id(&[0x00], 0), Err(Error::Invalid { .. })));
    assert_eq!(element_id(&[], 5), Err(Error::Truncated { at: 5 }));
    assert_eq!(
        element_id(&[0x1A, 0x45], 5),
        Err(Error::Truncated { at: 7 })
    );
}

#[test]
fn reads_sizes_and_knows_an_unknown_one() {
    assert_eq!(element_size(&[0x81], 0), Ok((Some(1), 1)));
    assert_eq!(element_size(&[0x40, 0x02], 0), Ok((Some(2), 2)));
    assert_eq!(element_size(&[0xFF], 0), Ok((None, 1)));
    assert_eq!(
        element_size(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], 0),
        Ok((None, 8))
    );
    assert_eq!(
        element_size(&[0x01, 0, 0, 0, 0, 0, 0x01, 0x00], 0),
        Ok((Some(256), 8))
    );
    assert!(matches!(
        element_size(&[0x00, 1], 0),
        Err(Error::Invalid { .. })
    ));
    assert_eq!(element_size(&[0x40], 3), Err(Error::Truncated { at: 4 }));
}

#[test]
fn walks_children_and_stops_at_one_that_runs_past_its_parent() {
    let data = [uint_el(0xD7, 1), uint_el(0x83, 2)].concat();
    let found: Vec<(u32, Vec<u8>, u64)> = children(&data, 100)
        .map(|c| c.map(|c| (c.id, c.body.to_vec(), c.at)))
        .collect::<Result<_, _>>()
        .unwrap();
    // Each child is a one-byte ID, an eight-byte size and a one-byte body.
    assert_eq!(found, vec![(0xD7, vec![1], 109), (0x83, vec![2], 119)]);

    let mut cut = el(0xD7, &[1, 2, 3]);
    cut.truncate(cut.len() - 1);
    let mut walk = children(&cut, 0);
    assert!(matches!(
        walk.next(),
        Some(Err(Error::Invalid { at: 0, .. }))
    ));
    assert!(walk.next().is_none(), "nothing after an error");

    let unknown = [0xD7, 0xFF, 0x01];
    assert!(matches!(
        children(&unknown, 0).next(),
        Some(Err(Error::Invalid { .. }))
    ));
}

#[test]
fn decodes_each_value_type() {
    assert_eq!(uint(&[], 0), Ok(0));
    assert_eq!(uint(&[0x01, 0x00], 0), Ok(256));
    assert!(uint(&[0; 9], 0).is_err());
    assert_eq!(sint(&[], 0), Ok(0));
    assert_eq!(sint(&[0x01, 0x6E, 0x36, 0x00], 0), Ok(24_000_000));
    assert_eq!(sint(&[0xFF, 0x38], 0), Ok(-200));
    assert_eq!(sint(&[0x80, 0, 0, 0, 0, 0, 0, 0], 0), Ok(i64::MIN));
    assert!(sint(&[0; 9], 0).is_err());
    assert_eq!(float(&[], 0), Ok(0.0));
    assert_eq!(float(&1.5f32.to_be_bytes(), 0), Ok(1.5));
    assert_eq!(float(&48_000.0f64.to_be_bytes(), 0), Ok(48_000.0));
    assert!(float(&[0; 3], 0).is_err());
    assert_eq!(string(b"eng\0\0", 0).as_deref(), Ok("eng"));
    assert!(string(b"caf\xE9", 0).is_err());
    assert!(string(b"a\nb", 0).is_err());
    assert_eq!(utf8("Français\0".as_bytes(), 0).as_deref(), Ok("Français"));
    assert!(utf8(b"\xFF\xFE", 0).is_err());
    assert_eq!(flag(&[1], 0), Ok(true));
    assert_eq!(flag(&[], 0), Ok(false));
}

#[test]
fn reads_a_header_and_a_body_from_a_source_within_the_limits() {
    let data = el(0x4282, b"matroska");
    let header = read_header(data.as_slice(), 0).unwrap();
    assert_eq!(
        header,
        Header {
            id: 0x4282,
            data_at: 10,
            size: Some(8)
        }
    );
    assert_eq!(header.end(), Some(18));
    assert_eq!(
        read_body(data.as_slice(), &header, &Limits::default()).unwrap(),
        b"matroska"
    );
    let tight = Limits {
        max_allocation: 7,
        ..Limits::default()
    };
    assert!(matches!(
        read_body(data.as_slice(), &header, &tight),
        Err(Error::TooLarge { at: 10, .. })
    ));
    assert_eq!(read_header(&data[..3], 0), Err(Error::Truncated { at: 3 }));
    assert_eq!(
        read_body(&data[..12], &header, &Limits::default()),
        Err(Error::Truncated { at: 12 })
    );
}

#[test]
fn a_body_longer_than_the_source_is_refused_before_anything_is_allocated() {
    // An element claiming 4 GiB (2^32 bytes) in a twelve-byte file.
    let data = [0x42, 0x82, 0x01, 0, 0, 0x01, 0, 0, 0, 0, 0, 0];
    let header = read_header(data.as_slice(), 0).unwrap();
    assert_eq!(header.size, Some(1 << 32));
    let unlimited = Limits {
        max_allocation: u64::MAX,
        ..Limits::default()
    };
    assert_eq!(
        read_body(data.as_slice(), &header, &unlimited),
        Err(Error::Truncated { at: 12 })
    );
}
