use super::*;
use crate::md5::{BlockMd5, Md5};
use crate::testing::{BitWriter, frame, header};

/// A verbatim subframe of `samples` in `bits` bits.
fn verbatim(w: &mut BitWriter, samples: &[i64], bits: u32) {
    w.put(0, 1).put(1, 6).put(0, 1);
    for &s in samples {
        w.signed(s, bits);
    }
}

fn decode(data: &[u8]) -> Result<(Vec<Vec<i32>>, usize), Error> {
    let mut decoder = FrameDecoder::new(None, Limits::default());
    let (block, len) = decoder.decode(data)?;
    let channels = (0..usize::from(block.channels))
        .map(|c| block.channel(c).unwrap().to_vec())
        .collect();
    Ok((channels, len))
}

const LEFT: [i64; 4] = [-32768, 32767, 100, -1];
const RIGHT: [i64; 4] = [32767, -32768, -100, 0];

#[test]
fn every_stereo_coding_gives_back_left_and_right() {
    let side: Vec<i64> = LEFT.iter().zip(RIGHT).map(|(l, r)| l - r).collect();
    let mid: Vec<i64> = LEFT.iter().zip(RIGHT).map(|(l, r)| (l + r) >> 1).collect();
    let codings: [(u8, &[i64], &[i64]); 4] = [
        (1, &LEFT, &RIGHT),
        (8, &LEFT, &side),
        (9, &side, &RIGHT),
        (10, &mid, &side),
    ];
    for (code, first, second) in codings {
        let data = frame(&header(0, 4, code, 4), |w| {
            verbatim(w, first, 16 + u32::from(code == 9));
            verbatim(w, second, 16 + u32::from(code != 9 && code != 1));
        });
        let (channels, len) = decode(&data).unwrap();
        assert_eq!(len, data.len());
        let want: Vec<Vec<i32>> = [LEFT, RIGHT]
            .iter()
            .map(|c| c.iter().map(|&v| v as i32).collect())
            .collect();
        assert_eq!(channels, want, "channel code {code}");
    }
}

#[test]
fn a_side_channel_of_32_bit_audio_takes_33_bits() {
    let left = [i64::from(i32::MIN), i64::from(i32::MAX)];
    let right = [i64::from(i32::MAX), i64::from(i32::MIN)];
    let side: Vec<i64> = left.iter().zip(right).map(|(l, r)| l - r).collect();
    let data = frame(&header(0, 2, 8, 7), |w| {
        verbatim(w, &left, 32);
        verbatim(w, &side, 33);
    });
    let (channels, _) = decode(&data).unwrap();
    assert_eq!(channels, [[i32::MIN, i32::MAX], [i32::MAX, i32::MIN]]);
}

#[test]
fn every_stereo_coding_at_depths_around_32_bits() {
    // Samples at the depth's extremes, where the sums and differences of 30-bit and wider
    // channels are largest, through every stereo coding; 30 bits and less are worked out in
    // 32 bits, more in 64.
    for depth in [8u8, 16, 24, 29, 30, 31, 32] {
        let (low, high) = (-(1i64 << (depth - 1)), (1i64 << (depth - 1)) - 1);
        let left = [low, high, high, low, 0, -1, high];
        let right = [high, low, high, low, -1, 0, 1];
        let side: Vec<i64> = left.iter().zip(right).map(|(l, r)| l - r).collect();
        let mid: Vec<i64> = left.iter().zip(right).map(|(l, r)| (l + r) >> 1).collect();
        let codings: [(u8, &[i64], &[i64]); 3] =
            [(8, &left, &side), (9, &side, &right), (10, &mid, &side)];
        for (code, first, second) in codings {
            let bits = u32::from(depth);
            let data = frame(&header(0, 7, code, 0), |w| {
                verbatim(w, first, bits + u32::from(code == 9));
                verbatim(w, second, bits + u32::from(code != 9));
            });
            let info = StreamInfo {
                min_block_size: 16,
                max_block_size: 16,
                min_frame_size: None,
                max_frame_size: None,
                sample_rate: 44_100,
                channels: 2,
                bits_per_sample: depth,
                total_samples: None,
                md5: [0; 16],
            };
            let mut decoder = FrameDecoder::new(Some(info), Limits::default());
            let (block, _) = decoder.decode(&data).unwrap();
            let want = |c: &[i64]| c.iter().map(|&v| v as i32).collect::<Vec<_>>();
            assert_eq!(block.channel(0), Some(&want(&left)[..]), "{depth} {code}");
            assert_eq!(block.channel(1), Some(&want(&right)[..]), "{depth} {code}");
            // One past the depth in each coding's worked-out channel is refused.
            let (first, second): (Vec<i64>, Vec<i64>) = match code {
                8 => (vec![low], vec![1]),
                9 => (vec![-1], vec![low]),
                _ => (vec![high], vec![2]),
            };
            let data = frame(&header(0, 1, code, 0), |w| {
                verbatim(w, &first, bits + u32::from(code == 9));
                verbatim(w, &second, bits + u32::from(code != 9));
            });
            assert!(
                matches!(
                    decoder.decode(&data),
                    Err(Error::Invalid {
                        what: "a stereo sample outside the frame's bit depth",
                        ..
                    })
                ),
                "{depth} {code}"
            );
        }
    }
}

#[test]
fn stereo_that_works_out_past_the_bit_depth_is_refused() {
    // Left −32768 and side 1 make right −32769.
    let data = frame(&header(0, 1, 8, 4), |w| {
        verbatim(w, &[-32768], 16);
        verbatim(w, &[1], 17);
    });
    assert!(matches!(
        decode(&data),
        Err(Error::Invalid {
            what: "a stereo sample outside the frame's bit depth",
            ..
        })
    ));
}

#[test]
fn a_bad_frame_crc_is_invalid_and_a_short_frame_truncated() {
    let mut data = frame(&header(0, 2, 0, 1), |w| verbatim(w, &[1, 2], 8));
    for len in 0..data.len() {
        assert!(
            matches!(decode(&data[..len]), Err(Error::Truncated { .. })),
            "{len}"
        );
    }
    let last = data.len() - 1;
    data[last] ^= 1;
    assert!(matches!(
        decode(&data),
        Err(Error::Invalid {
            what: "a frame whose CRC doesn't match",
            ..
        })
    ));
}

#[test]
fn sample_rate_and_bit_depth_from_streaminfo() {
    // Codes 0: both from STREAMINFO, which must then be given.
    let mut h = vec![0xff, 0xf8, 0x70, 0x00, 0x00];
    h.extend(1u16.to_be_bytes());
    let data = frame(&h, |w| verbatim(w, &[5, -6], 12));
    assert!(matches!(
        decode(&data),
        Err(Error::Invalid {
            what: "a frame that refers to a STREAMINFO not given",
            ..
        })
    ));
    let info = StreamInfo {
        min_block_size: 16,
        max_block_size: 16,
        min_frame_size: None,
        max_frame_size: None,
        sample_rate: 12_345,
        channels: 1,
        bits_per_sample: 12,
        total_samples: None,
        md5: [0; 16],
    };
    let mut decoder = FrameDecoder::new(Some(info), Limits::default());
    let (block, _) = decoder.decode(&data).unwrap();
    assert_eq!((block.sample_rate, block.bits_per_sample), (12_345, 12));
    assert_eq!(block.channel(0), Some(&[5, -6][..]));
    assert_eq!(block.channel(1), None);
}

#[test]
fn a_block_past_the_allocation_limit_is_refused() {
    let data = frame(&header(0, 1000, 7, 4), |_| {});
    let limits = Limits {
        // The block and a stereo frame's working copy, 4 bytes a sample each, and a wide side.
        max_allocation: 8 * 1000 * 8 + 1000 * 8 - 1,
        ..Limits::default()
    };
    assert!(matches!(
        FrameDecoder::new(None, limits).decode(&data),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn the_md5_of_rfc_9639s_first_example() {
    // RFC 9639, D.1: one stereo sample, 25588 and 10416, whose MD5 STREAMINFO gives.
    let samples = [25588, 10416];
    let block = Block {
        sample_rate: 44_100,
        bits_per_sample: 16,
        channels: 2,
        len: 1,
        samples: &samples,
    };
    let mut md5 = Md5::new();
    block.update_md5(&mut md5);
    let want = [
        0x3e, 0x84, 0xb4, 0x18, 0x07, 0xdc, 0x69, 0x03, 0x07, 0x58, 0x6a, 0x3d, 0xad, 0x1a, 0x2e,
        0x0f,
    ];
    assert_eq!(md5.finish(), want);
}

#[test]
fn the_md5_of_samples_of_odd_widths() {
    // 12-bit samples take two bytes each, sign-extended (RFC 9639, 8.2); 20-bit ones three.
    let samples = [-1, 0x7FF, -0x800];
    let block = Block {
        sample_rate: 8_000,
        bits_per_sample: 12,
        channels: 1,
        len: 3,
        samples: &samples,
    };
    let mut md5 = Md5::new();
    block.update_md5(&mut md5);
    let mut want = Md5::new();
    want.update(&[0xFF, 0xFF, 0xFF, 0x07, 0x00, 0xF8]);
    assert_eq!(md5.finish(), want.finish());
    let samples = [-2, 0x7FFFF];
    let block = Block {
        bits_per_sample: 20,
        len: 2,
        samples: &samples,
        ..block
    };
    let mut md5 = Md5::new();
    block.update_md5(&mut md5);
    let mut want = Md5::new();
    want.update(&[0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0x07]);
    assert_eq!(md5.finish(), want.finish());
}

/// The frames of one of RFC 9639's example files, from byte `at` on, decoded one after another
/// with its STREAMINFO: the samples, interleaved, and whether they match its MD5.
fn rfc_example(file: &[u8], at: usize) -> (Vec<i32>, bool) {
    let info = pieria_headers::flac::parse_header(file).unwrap();
    let mut decoder = FrameDecoder::new(Some(info), Limits::default());
    let (mut samples, mut md5, mut at) = (Vec::new(), Md5::new(), at);
    while at < file.len() {
        let (block, len) = decoder.decode(&file[at..]).unwrap();
        block.interleave(&mut samples);
        block.update_md5(&mut md5);
        at += len;
    }
    (samples, md5.finish() == info.md5)
}

#[test]
fn rfc_9639s_example_frames() {
    use crate::testing::{D1, D2, D3};
    // D.1: two verbatim subframes with wasted bits.
    assert_eq!(rfc_example(&D1, 42), (vec![25588, 10416], true));
    // D.2: two frames of fixed predictors, the first side-right stereo; D.2.9 lists the samples.
    let (samples, matches) = rfc_example(&D2, 0x88);
    assert!(matches);
    assert_eq!(samples.len(), 38);
    assert_eq!(samples[..4], [10372, 6070, 18041, 10545]);
    assert_eq!(samples[36..], [-16054, -9410]);
    // D.3: a linear predictor with several partitions; table 49 gives the first samples.
    let (samples, matches) = rfc_example(&D3, 42);
    assert!(matches);
    assert_eq!(samples[..4], [0, 79, 111, 78]);
}
