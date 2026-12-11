use super::*;

/// The chunks of a PNG file, as type and data, checking each one's CRC.
fn chunks(file: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    assert_eq!(file[..8], SIGNATURE);
    let mut rest = &file[8..];
    let mut out = Vec::new();
    while !rest.is_empty() {
        let length = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let body = &rest[4..8 + length];
        let crc = u32::from_be_bytes(rest[8 + length..12 + length].try_into().unwrap());
        assert_eq!(crc, crc32_ieee(body));
        out.push((body[..4].try_into().unwrap(), body[4..].to_vec()));
        rest = &rest[12 + length..];
    }
    out
}

#[test]
fn writes_rgba_that_reads_back() {
    let rgba: Vec<u8> = (0..2 * 3 * 4).map(|i| i as u8 * 10).collect();
    let file = png(2, 3, &rgba, &Limits::default()).unwrap();
    let chunks = chunks(&file);
    let kinds: Vec<&[u8; 4]> = chunks.iter().map(|(k, _)| k).collect();
    assert_eq!(kinds, [b"IHDR", b"IDAT", b"IEND"]);
    assert_eq!(chunks[0].1, [0, 0, 0, 2, 0, 0, 0, 3, 8, 6, 0, 0, 0]);
    let raw = pieria_inflate::zlib(&chunks[1].1, &Limits::default()).unwrap();
    let rows: Vec<&[u8]> = raw.chunks(9).collect();
    assert_eq!(rows.len(), 3);
    for (row, expected) in rows.iter().zip(rgba.chunks(8)) {
        assert_eq!(row[0], 0);
        assert_eq!(&row[1..], expected);
    }
}

#[test]
fn splits_large_pictures_into_stored_blocks() {
    // 200 × 100 pixels: 80,100 bytes with the filter bytes, two stored blocks.
    let rgba = vec![7; 200 * 100 * 4];
    let file = png(200, 100, &rgba, &Limits::default()).unwrap();
    let idat = &chunks(&file)[1].1;
    assert_eq!(idat[2], 0, "the first block isn't the last");
    let raw = pieria_inflate::zlib(idat, &Limits::default()).unwrap();
    assert_eq!(raw.len(), 80_100);
}

#[test]
fn refuses_pixels_that_dont_fill_the_size() {
    let limits = Limits::default();
    assert!(png(2, 2, &[0; 15], &limits).is_err());
    assert!(png(0, 0, &[], &limits).is_err());
    let tight = Limits {
        max_allocation: 100,
        ..limits
    };
    assert!(png(10, 10, &[0; 400], &tight).is_err());
}
