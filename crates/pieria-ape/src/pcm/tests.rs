use super::*;
use crate::header::Level;

fn info(channels: u8, bits_per_sample: u8, float: bool) -> Info {
    Info {
        version: 3990,
        level: Level::Fast,
        sample_rate: 48_000,
        channels,
        bits_per_sample,
        float,
        frame_samples: 1,
        last_frame_samples: 1,
        frames: 1,
        mask: 0,
    }
}

#[test]
fn packed_samples_unpack_planar() {
    for bits in [8u8, 16, 24, 32] {
        let top = i32::MAX >> (32 - bits);
        let mut bytes = Vec::new();
        pack(&[top, -top - 1, 0, -1, 1, -5], bits, &mut bytes);
        assert_eq!(bytes.len(), 6 * usize::from(bits / 8));
        let mut unpacked = Unpacked::default();
        let Samples::Int(block) = unpacked.of(&bytes, &info(2, bits, false)) else {
            panic!("floats from integers");
        };
        assert_eq!((block.len, block.bits_per_sample), (3, bits));
        assert_eq!(block.samples, [top, 0, 1, -top - 1, -1, -5]);
    }
    let mut bytes = Vec::new();
    pack(&[0, -128, 127], 8, &mut bytes);
    assert_eq!(
        bytes,
        [128, 0, 255],
        "8-bit samples are unsigned in WAV files"
    );
}

#[test]
fn a_middle_and_a_difference_give_both_channels() {
    // The halves are rounded to zero.
    let mut samples = [10, 3, 10, -3, -7, 0];
    unpair(&mut samples, &info(2, 16, false));
    assert_eq!(samples, [9, 12, 11, 8, -7, -7]);
    // Six channels pair the first two and the last two; at 32 bits none.
    let mut samples = [10, 2, 5, 6, 20, -4];
    unpair(&mut samples, &info(6, 32, false));
    assert_eq!(samples, [10, 2, 5, 6, 20, -4]);
    unpair(&mut samples, &info(6, 16, false));
    assert_eq!(samples, [9, 11, 5, 6, 22, 18]);
}
