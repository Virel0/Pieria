use super::*;

#[test]
fn interleaving_and_scaling() {
    let samples = [1, 2, 3, -4, -5, -6];
    let block = Block {
        sample_rate: 44_100,
        bits_per_sample: 4,
        channels: 2,
        len: 3,
        samples: &samples,
    };
    let mut out = vec![9];
    block.interleave(&mut out);
    assert_eq!(out, [9, 1, -4, 2, -5, 3, -6]);
    let scaled: Vec<f32> = block.channel_f32(1).unwrap().collect();
    assert_eq!(scaled, [-0.5, -0.625, -0.75]);
    assert!(block.channel(2).is_none());
}

#[test]
fn full_scale_at_8_and_32_bits() {
    let samples = [-128, 127];
    let block = Block {
        sample_rate: 8_000,
        bits_per_sample: 8,
        channels: 1,
        len: 2,
        samples: &samples,
    };
    let scaled: Vec<f32> = block.channel_f32(0).unwrap().collect();
    assert_eq!(scaled, [-1.0, 127.0 / 128.0]);
    let samples = [i32::MIN];
    let block = Block {
        bits_per_sample: 32,
        len: 1,
        samples: &samples,
        ..block
    };
    assert_eq!(block.channel_f32(0).unwrap().collect::<Vec<_>>(), [-1.0]);
}

#[test]
fn float_blocks_interleave() {
    let samples = [0.5, -0.25, 1.5, 0.0, -1.0, 2.0];
    let block = FloatBlock {
        sample_rate: 48_000,
        channels: 3,
        len: 2,
        samples: &samples,
    };
    assert_eq!(block.channel(1).unwrap(), [1.5, 0.0]);
    let mut out = Vec::new();
    block.interleave(&mut out);
    assert_eq!(out, [0.5, 1.5, -1.0, -0.25, 0.0, 2.0]);
}

#[test]
fn an_empty_block_has_only_its_channels() {
    let block = FloatBlock {
        sample_rate: 48_000,
        channels: 2,
        len: 0,
        samples: &[],
    };
    assert_eq!(block.channel(1), Some(&[][..]));
    assert_eq!(block.channel(2), None);
}
