use super::*;

fn ints(encoding: Encoding, channels: u8, data: &[u8]) -> (Vec<Vec<i32>>, u8) {
    let mut decoder = Decoder::new(encoding, channels, 8_000, Limits::default());
    let Ok(Audio::Int(block)) = decoder.decode(data) else {
        panic!("not integers");
    };
    let planes = (0..usize::from(channels))
        .map(|c| block.channel(c).unwrap().to_vec())
        .collect();
    (planes, block.bits_per_sample)
}

fn floats(encoding: Encoding, channels: u8, data: &[u8]) -> Vec<Vec<f32>> {
    let mut decoder = Decoder::new(encoding, channels, 8_000, Limits::default());
    let Ok(Audio::Float(block)) = decoder.decode(data) else {
        panic!("not floats");
    };
    (0..usize::from(channels))
        .map(|c| block.channel(c).unwrap().to_vec())
        .collect()
}

fn signed(bytes: u8, big_endian: bool) -> Encoding {
    Encoding::Signed { bytes, big_endian }
}

#[test]
fn integers_of_every_width_and_order() {
    assert_eq!(
        ints(Encoding::Unsigned8, 2, &[0, 255, 128, 127]),
        (vec![vec![-128, 0], vec![127, -1]], 8)
    );
    assert_eq!(
        ints(signed(1, true), 1, &[0x80, 0x7F, 0xFF]),
        (vec![vec![-128, 127, -1]], 8)
    );
    assert_eq!(
        ints(signed(2, false), 2, &[0x00, 0x80, 0xFF, 0x7F]),
        (vec![vec![-32768], vec![32767]], 16)
    );
    assert_eq!(
        ints(signed(2, true), 1, &[0x80, 0x00, 0xFF, 0xFE]),
        (vec![vec![-32768, -2]], 16)
    );
    let le24 = [0x00, 0x00, 0x80, 0xFF, 0xFF, 0x7F, 0x01, 0x00, 0x00];
    assert_eq!(
        ints(signed(3, false), 3, &le24),
        (vec![vec![-0x80_0000], vec![0x7F_FFFF], vec![1]], 24)
    );
    let be24 = [0x80, 0x00, 0x00, 0xFF, 0xFF, 0xFE];
    assert_eq!(
        ints(signed(3, true), 1, &be24),
        (vec![vec![-0x80_0000, -2]], 24)
    );
    let le32 = [0, 0, 0, 0x80, 0xFF, 0xFF, 0xFF, 0x7F];
    assert_eq!(
        ints(signed(4, false), 1, &le32),
        (vec![vec![i32::MIN, i32::MAX]], 32)
    );
    let be32 = [0x80, 0, 0, 0, 0, 0, 0, 1];
    assert_eq!(
        ints(signed(4, true), 2, &be32),
        (vec![vec![i32::MIN], vec![1]], 32)
    );
}

#[test]
fn floats_of_both_widths_and_orders() {
    let float = |bytes, big_endian| Encoding::Float { bytes, big_endian };
    let le: Vec<u8> = [0.5f32, -1.5]
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    assert_eq!(floats(float(4, false), 2, &le), [[0.5], [-1.5]]);
    let be: Vec<u8> = [0.25f32, 2.0]
        .iter()
        .flat_map(|f| f.to_be_bytes())
        .collect();
    assert_eq!(floats(float(4, true), 1, &be), [[0.25, 2.0]]);
    // f64 rounds to the nearest f32.
    let x = 0.1f64;
    assert_eq!(floats(float(8, false), 1, &x.to_le_bytes()), [[0.1f32]]);
    assert_eq!(floats(float(8, true), 1, &(-x).to_be_bytes()), [[-0.1f32]]);
}

#[test]
fn a_part_of_a_frame_is_left_out() {
    let (planes, _) = ints(signed(2, false), 2, &[1, 0, 2, 0, 3, 0, 4]);
    assert_eq!(planes, [vec![1], vec![2]]);
    let mut decoder = Decoder::new(signed(3, false), 2, 8_000, Limits::default());
    let block = decoder.decode(&[1, 2, 3]).unwrap();
    assert!(block.is_empty());
}

#[test]
fn a_block_past_the_allocation_limit_is_refused() {
    let limits = Limits {
        max_allocation: 15,
        ..Limits::default()
    };
    let mut decoder = Decoder::new(Encoding::Unsigned8, 1, 8_000, limits);
    assert!(decoder.decode(&[0; 3]).is_ok());
    assert!(matches!(
        decoder.decode(&[0; 4]),
        Err(Error::TooLarge { .. })
    ));
}
