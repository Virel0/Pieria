//! Encodes any bytes as PCM with `pieria-flac`'s encoder, at settings the first bytes choose, on
//! one to three threads, and decodes the stream with its decoder: nothing panics, every sample
//! comes back as it went in, and STREAMINFO's MD5 matches the audio.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::audio::Block;
use pieria_core::{Limits, Threads};
use pieria_flac::{
    Encoder, Md5Check, STREAMINFO_AT, Settings, each_block, file_header, read, stream_info_block,
};

/// Block sizes from the smallest STREAMINFO allows to the one Melete asks for.
const BLOCK_SIZES: [u16; 8] = [16, 17, 100, 192, 576, 1000, 1152, 4096];

/// Sample rates with a code of their own, in kHz, in Hz, in tens of Hz, and none of those.
const RATES: [u32; 6] = [44_100, 8_000, 12_000, 37_800, 100_010, 700_001];

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d], pcm)) = data.split_first_chunk::<4>() else {
        return;
    };
    let channels = 1 + a % 8;
    let threads = Threads::new(1 + usize::from(a / 8 % 3));
    let bits = 4 + b % 29;
    let mut settings = Settings::new(RATES[usize::from(c % 6)], channels, bits);
    settings.block_size = BLOCK_SIZES[usize::from(c / 6 % 8)];
    settings.level = d % 9;
    // How long each pushed block is, from the high bits.
    let chunk = 1 + usize::from(d / 9) * 37;
    let count = usize::from(channels);
    let samples: Vec<i32> = pcm
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&s| {
            let v = i32::from_le_bytes(s);
            // Within `bits` bits, sign-extended.
            (v << (32 - u32::from(bits))) >> (32 - u32::from(bits))
        })
        .collect();
    let len = samples.len() / count;
    // Planar, as the encoder takes it.
    let planar: Vec<i32> = (0..count)
        .flat_map(|ch| samples.iter().skip(ch).step_by(count).take(len).copied())
        .collect();
    let mut encoder = Encoder::with_threads(settings, &Limits::default(), threads).unwrap();
    let mut out = file_header(&encoder.stream_info(), &[("T", "x")], 3).unwrap();
    let mut keep = |f: pieria_flac::Frame<'_>| {
        assert!(f.samples > 0 && f.samples <= u32::from(settings.block_size));
        out.extend_from_slice(f.data);
        Ok(())
    };
    let mut at = 0;
    while at < len {
        let take = chunk.min(len - at);
        let block_samples: Vec<i32> = (0..count)
            .flat_map(|ch| planar[ch * len + at..ch * len + at + take].iter().copied())
            .collect();
        let block = Block {
            sample_rate: settings.sample_rate,
            bits_per_sample: bits,
            channels,
            len: take,
            samples: &block_samples,
        };
        encoder.push(&block, &mut keep).unwrap();
        at += take;
    }
    let info = encoder.finish(&mut keep).unwrap();
    let at = STREAMINFO_AT as usize;
    out[at..at + 34].copy_from_slice(&stream_info_block(&info));

    let file = read(&out[..], &Limits::default()).unwrap();
    assert_eq!(file.info, info);
    let mut back: Vec<Vec<i32>> = vec![Vec::new(); count];
    let decoded = each_block(&out[..], &file, &Limits::default(), true, |block| {
        for (ch, to) in back.iter_mut().enumerate() {
            to.extend_from_slice(block.channel(ch).unwrap());
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(decoded.samples, len as u64);
    assert_eq!(decoded.skipped, 0);
    if len > 0 {
        assert_eq!(decoded.md5, Md5Check::Matches);
    }
    for (ch, got) in back.iter().enumerate() {
        assert_eq!(got[..], planar[ch * len..(ch + 1) * len]);
    }
});
