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
