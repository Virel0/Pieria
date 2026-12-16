use super::*;

/// A substream X96 header of `sets` (bytes, channels), its CRC right, then the sets as zeros.
fn header(revision: u32, sets: &[(usize, usize)]) -> Vec<u8> {
    let mut bits: Vec<(u32, u32)> = vec![(0, 6), (revision, 4), (1, 1), (sets.len() as u32 - 1, 2)];
    bits.extend(sets.iter().map(|&(b, _)| (b as u32 - 1, 12)));
    bits.extend(sets.iter().map(|&(_, c)| (c as u32 - 1, 3)));
    let mut out = Vec::new();
    let (mut acc, mut held) = (0u64, 0);
    for (v, n) in bits {
        acc = acc << n | u64::from(v);
        held += n;
        while held >= 8 {
            held -= 8;
            out.push((acc >> held) as u8);
        }
    }
    if held > 0 {
        out.push((acc << (8 - held)) as u8);
    }
    let size = 4 + out.len() + 2;
    out[0] |= ((size - 1) as u8) << 2;
    let crc = crate::xll::crc16(&out);
    let mut data = 0x1D95_F262u32.to_be_bytes().to_vec();
    data.extend(out);
    data.extend(crc.to_be_bytes());
    data.resize(size + sets.iter().map(|s| s.0).sum::<usize>(), 0);
    data
}

#[test]
fn substream_headers_give_their_sets() {
    let data = header(1, &[(30, 5), (20, 2)]);
    let frame = substream(&data, 0).unwrap();
    let start = data.len() - 50;
    assert_eq!(frame.sets, [(start, 30, 5), (start + 30, 20, 2)]);
    // A damaged header, sets past the data, and revisions a decoder may ignore.
    let mut bad = data.clone();
    bad[6] ^= 0x80;
    assert!(matches!(substream(&bad, 0), Err(Error::Invalid { .. })));
    assert!(matches!(
        substream(&data[..data.len() - 1], 0),
        Err(Error::Invalid { .. })
    ));
    for revision in [0, 9] {
        let data = header(revision, &[(30, 5)]);
        assert!(matches!(
            substream(&data, 0),
            Err(Error::Unsupported { .. })
        ));
    }
}

#[test]
fn core_frame_sizes_say_where_x96_is() {
    let mut frame = vec![0u8; 200];
    frame[100..104].copy_from_slice(&0x1D95_F262u32.to_be_bytes());
    frame[104..106].copy_from_slice(&((99u16) << 4).to_be_bytes());
    assert!(core_fits(&frame, 100));
    assert!(!core_fits(&frame, 96));
}
