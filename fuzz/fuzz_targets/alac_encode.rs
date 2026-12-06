//! Encodes any bytes as PCM with `pieria-alac`'s encoder, at settings the first bytes choose, on
//! one to three threads, and decodes every frame with its decoder: nothing panics, every frame
//! is within the cookie's largest, and every sample comes back as it went in.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_alac::{Config, Decoder, Encoder, Frame, Settings};
use pieria_core::audio::Block;
use pieria_core::{Limits, Threads};

/// Frame lengths from the shortest to the one both encoders write.
const FRAME_LENGTHS: [u32; 6] = [1, 2, 17, 352, 1000, 4096];

/// Bit depths the format takes.
const DEPTHS: [u8; 4] = [16, 20, 24, 32];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c], pcm)) = data.split_first_chunk::<3>() else {
        return;
    };
    let channels = 1 + a % 8;
    let depth = DEPTHS[usize::from(a / 8 % 4)];
    let threads = 1 + usize::from(a / 32 % 3);
    let settings = Settings {
        frame_length: FRAME_LENGTHS[usize::from(b % 6)],
        ..Settings::new(8_000 + u32::from(b / 6) * 1_000, channels, depth)
    };
    // How long each pushed block is.
    let chunk = 1 + usize::from(c) * 37;
    let count = usize::from(channels);
    let unused = 32 - u32::from(depth);
    let samples: Vec<i32> = pcm
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&s| (i32::from_le_bytes(s) << unused) >> unused)
        .collect();
    let len = samples.len() / count;
    let planar: Vec<i32> = (0..count)
        .flat_map(|ch| samples.iter().skip(ch).step_by(count).take(len).copied())
        .collect();
    let limits = Limits::default();
    let mut encoder = Encoder::with_threads(settings, Threads::new(threads), &limits).unwrap();
    let mut frames: Vec<(Vec<u8>, u64, u32)> = Vec::new();
    let mut keep = |f: Frame<'_>| {
        assert!(f.samples > 0 && f.samples <= settings.frame_length);
        frames.push((f.data.to_vec(), f.first_sample, f.samples));
        Ok(())
    };
    let mut at = 0;
    while at < len {
        let take = chunk.min(len - at);
        let piece: Vec<i32> = (0..count)
            .flat_map(|ch| planar[ch * len + at..ch * len + at + take].iter().copied())
            .collect();
        let block = Block {
            sample_rate: settings.sample_rate,
            bits_per_sample: depth,
            channels,
            len: take,
            samples: &piece,
        };
        encoder.push(&block, &mut keep).unwrap();
        at += take;
    }
    let config = encoder.finish(&mut keep).unwrap();
    let config = Config::parse(&config.cookie()).unwrap();
    let mut decoder = Decoder::new(config, limits);
    let mut next = 0u64;
    for (data, first, n) in &frames {
        assert_eq!(*first, next);
        assert!(data.len() as u32 <= config.max_frame_bytes);
        let block = decoder.decode(data).unwrap();
        assert_eq!(block.len, *n as usize);
        for ch in 0..count {
            let from = ch * len + *first as usize;
            assert_eq!(
                block.channel(ch).unwrap(),
                &planar[from..from + *n as usize]
            );
        }
        next += u64::from(*n);
    }
    assert_eq!(next, len as u64);
});
