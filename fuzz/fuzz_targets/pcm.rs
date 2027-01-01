//! Reads any bytes as a WAV or AIFF file, reads all its samples and lists its chunks, decodes them as interleaved
//! PCM of every encoding, as a container's track gives them, and as a Blu-ray LPCM packet.
//! Nothing panics, and every block holds what it says: its channels, whole, and integers within
//! their width.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_pcm::tracks::BluRayDecoder;
use pieria_pcm::{Audio, Decoder, Encoding, chunks, each_block, read};

/// Checks what every block promises.
fn check(block: &Audio, channels: u8) {
    match block {
        Audio::Int(block) => {
            assert_eq!(block.channels, channels);
            assert!(matches!(block.bits_per_sample, 8 | 16 | 24 | 32));
            let top = 1i64 << (block.bits_per_sample - 1);
            for c in 0..usize::from(channels) {
                let samples = block.channel(c).unwrap();
                assert_eq!(samples.len(), block.len);
                assert!(samples.iter().all(|&s| (-top..top).contains(&i64::from(s))));
            }
            assert!(block.channel(usize::from(channels)).is_none());
        }
        Audio::Float(block) => {
            assert_eq!(block.channels, channels);
            for c in 0..usize::from(channels) {
                assert_eq!(block.channel(c).unwrap().len(), block.len);
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    if let Ok(file) = read(data, &limits) {
        assert!(file.channels > 0 && file.sample_rate > 0);
        assert!(file.valid_bits > 0 && file.valid_bits <= file.encoding.bytes() * 8);
        assert!(file.order.is_empty() || file.order.len() == usize::from(file.channels));
        let mut blocks = 0u32;
        let _ = each_block(data, &file, &limits, |block| {
            check(block, file.channels);
            blocks += 1;
            Ok(if blocks < 1000 {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            })
        });
    }
    let listed = chunks(data, &limits).unwrap();
    assert!(listed.iter().all(|c| c.at >= 20 && c.at <= data.len() as u64));
    assert!(listed.is_sorted_by(|a, b| a.at < b.at));
    let mut bluray = BluRayDecoder::new(limits);
    if let Ok(block) = bluray.decode(data) {
        assert!(matches!(block.bits_per_sample, 16 | 24));
        check(&Audio::Int(block), block.channels);
    }
    let Some((&first, rest)) = data.split_first() else {
        return;
    };
    let channels = first % 9 + 1;
    let encodings = [
        Encoding::Unsigned8,
        Encoding::Signed {
            bytes: 1,
            big_endian: false,
        },
        Encoding::Signed {
            bytes: 2,
            big_endian: false,
        },
        Encoding::Signed {
            bytes: 2,
            big_endian: true,
        },
        Encoding::Signed {
            bytes: 3,
            big_endian: false,
        },
        Encoding::Signed {
            bytes: 3,
            big_endian: true,
        },
        Encoding::Signed {
            bytes: 4,
            big_endian: false,
        },
        Encoding::Signed {
            bytes: 4,
            big_endian: true,
        },
        Encoding::Float {
            bytes: 4,
            big_endian: false,
        },
        Encoding::Float {
            bytes: 8,
            big_endian: true,
        },
    ];
    for encoding in encodings {
        let mut decoder = Decoder::new(encoding, channels, 48_000, limits);
        if let Ok(block) = decoder.decode(rest) {
            check(&block, channels);
            let width = usize::from(channels) * usize::from(encoding.bytes());
            assert_eq!(block.len(), rest.len() / width);
        }
    }
});
