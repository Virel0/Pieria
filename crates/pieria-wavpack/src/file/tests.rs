use super::*;

#[test]
fn splits_a_matroska_frame_into_its_blocks() {
    let both = flag::INITIAL | flag::FINAL;
    // One block: samples, flags, checksum, sub-blocks.
    let mut one = 4096u32.to_le_bytes().to_vec();
    one.extend(both.to_le_bytes());
    one.extend(7u32.to_le_bytes());
    one.extend([0x0A, 0x01, 0xAA, 0xBB]);
    let blocks: Vec<_> = matroska_blocks(&one, 0x410)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!((blocks[0].0.samples, blocks[0].0.crc), (4096, 7));
    assert_eq!(blocks[0].1, [0x0A, 0x01, 0xAA, 0xBB]);
    // Two: each with its size.
    let mut two = 100u32.to_le_bytes().to_vec();
    for (flags, body) in [(flag::INITIAL, &[1u8, 2][..]), (flag::FINAL, &[3, 4, 5, 6])] {
        two.extend(flags.to_le_bytes());
        two.extend(0u32.to_le_bytes());
        two.extend((body.len() as u32).to_le_bytes());
        two.extend(body);
    }
    let blocks: Vec<_> = matroska_blocks(&two, 0x410)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[1].1, [3, 4, 5, 6]);
    assert!(blocks[1].0.last() && blocks[1].0.samples == 100);
    assert!(matroska_blocks(&two[..14], 0x410).any(|b| b.is_err()));
}

#[test]
fn steps_over_what_isnt_a_block() {
    let data = b"APETAGEX and other things, no blocks".to_vec();
    let decoded = each_frame(data.as_slice(), &Limits::default(), |_| {
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(decoded, 0);
}

/// A block of a Matroska frame, as `matroska_blocks` would give it.
fn block(flags: u32, body_len: usize) -> Header {
    Header {
        size: HEADER + body_len,
        version: 0x410,
        block_index: 0,
        total_samples: None,
        samples: 100,
        flags,
        crc: 1,
    }
}

#[test]
fn pairs_each_block_of_a_matroska_frame_with_its_correction() {
    let both = flag::HYBRID | flag::INITIAL | flag::FINAL;
    // One block: the correction's checksum, then its sub-blocks to the end.
    let one = [7, 0, 0, 0, 0x0B, 0x01, 0xAA, 0xBB];
    let mut c = MatroskaCorrections::new(&one);
    let (header, body) = c.paired(&block(both, 10)).unwrap();
    assert_eq!(
        (header.crc, header.size, header.flags),
        (7, HEADER + 4, both)
    );
    assert_eq!(body, [0x0B, 0x01, 0xAA, 0xBB]);
    assert!(c.paired(&block(both, 10)).is_none());
    // Three: each with its size; the second's block isn't hybrid, so it has none.
    let mut three = Vec::new();
    for (crc, body) in [(5u32, &[1u8, 2][..]), (6, &[]), (8, &[3, 4, 5, 6])] {
        three.extend(crc.to_le_bytes());
        three.extend((body.len() as u32).to_le_bytes());
        three.extend(body);
    }
    let mut c = MatroskaCorrections::new(&three);
    let first = c.paired(&block(flag::HYBRID | flag::INITIAL, 2)).unwrap();
    assert_eq!((first.0.crc, first.1), (5, &[1u8, 2][..]));
    assert!(c.paired(&block(0, 0)).is_none());
    let last = c.paired(&block(flag::HYBRID | flag::FINAL, 4)).unwrap();
    assert_eq!((last.0.crc, last.1), (8, &[3u8, 4, 5, 6][..]));
    // Cut short: none for that block or any after it.
    let mut c = MatroskaCorrections::new(&three[..9]);
    assert!(c.paired(&block(flag::HYBRID | flag::INITIAL, 2)).is_none());
    assert!(c.paired(&block(flag::HYBRID, 0)).is_none());
    // A size past the end, or no data.
    let mut huge = 0u32.to_le_bytes().to_vec();
    huge.extend(u32::MAX.to_le_bytes());
    assert!(
        MatroskaCorrections::new(&huge)
            .paired(&block(flag::HYBRID, 0))
            .is_none()
    );
    assert!(
        MatroskaCorrections::new(&[])
            .paired(&block(both, 0))
            .is_none()
    );
}
