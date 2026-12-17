//! Decodes any bytes as DTS-HD LBR frames one after another, a byte on after each error, then
//! as the chunks of an LBR frame behind a header that sets the decoder up, so that inputs reach
//! the tonal chunks without having to find a substream header and a frame chunk, then as the
//! first channel pair's grid 1 chunk, which scales the residual part's noise and with its stereo
//! part sets each channel's gains, then as its first
//! time samples chunk, behind a grid 1 chunk and the data's first byte as the quantizer profile
//! of a high resolution grid chunk, then as its second time samples chunk behind those and a
//! first one of LPC codes alone, the next byte setting the original bit rate's high bits, which
//! give `G3AvgOnlyStartSB` 21, 24 or 32. Nothing panics,
//! a frame that decodes takes some of the data and no more, and every frame holds 4,096 finite
//! samples on each of its two channels, marked incomplete.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_dts::{LbrDecoder, LbrFrame};

/// The LBR header that sets the decoder up (table 9-1): 48 kHz, 5.1 with an embedded stereo
/// downmix and LFE, no band limit, version 8.0, original and scaled bit rates of 128,000 bit/s.
const HEADER: [u8; 16] = [
    0x0a, 0x80, 0x19, 0x21, 2, 12, 0x0f, 0x00, 0x00, 0x08, 0x36, 0x11, 0x00, 0xf4, 0x00, 0xf4,
];

/// Checks what every frame promises.
fn check(frame: &LbrFrame) {
    let audio = frame.audio;
    assert!(!frame.complete);
    assert_eq!((audio.channels, audio.len, audio.sample_rate), (2, 4096, 48_000));
    for c in 0..2 {
        let samples = audio.channel(c).unwrap();
        assert_eq!(samples.len(), 4096);
        assert!(samples.iter().all(|s| s.is_finite()));
    }
    assert!(audio.channel(2).is_none());
}

fuzz_target!(|data: &[u8]| {
    let mut decoder = LbrDecoder::new();
    let mut at = 0;
    for _ in 0..64 {
        let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) else {
            break;
        };
        match decoder.decode(rest) {
            Ok((frame, len)) => {
                assert!(len > 0 && len <= rest.len());
                check(&frame);
                at += len;
            }
            Err(_) => at += 1,
        }
    }
    // The data as the frame chunk's children, twice, so that the second frame's tones add to
    // the first's.
    let len = u16::try_from(data.len()).unwrap_or(u16::MAX);
    let mut asset = HEADER.to_vec();
    asset.push(0x86);
    asset.extend(len.to_be_bytes());
    asset.extend_from_slice(&data[..usize::from(len)]);
    let mut decoder = LbrDecoder::new();
    for _ in 0..2 {
        if let Ok(frame) = decoder.decode_asset(&asset) {
            check(&frame);
        }
    }
    // The data as a grid 1 chunk (ID 0x30, standard form) in a frame chunk, twice, so that the
    // second frame's first transforms take in the first's last samples.
    let data = &data[..usize::from(len.min(u16::MAX - 3))];
    let mut asset = HEADER.to_vec();
    asset.push(0x86);
    asset.extend((data.len() as u16 + 3).to_be_bytes());
    asset.push(0xb0);
    asset.extend((data.len() as u16).to_be_bytes());
    asset.extend_from_slice(data);
    let mut decoder = LbrDecoder::new();
    for _ in 0..2 {
        if let Ok(frame) = decoder.decode_asset(&asset) {
            check(&frame);
        }
    }
    // The data's first byte as a quantizer profile (chunk 0x40) and the rest as a first time
    // samples chunk (ID 0x50, standard form) behind a grid 1 chunk, twice, so that the second
    // frame's noise runs on from the first's.
    let Some((&profile, data)) = data.split_first() else {
        return;
    };
    let data = &data[..data.len().min(usize::from(u16::MAX) - 16)];
    let grid = [0x30, 4, 0x55, 0x55, 0x55, 0x55];
    let mut children = grid.to_vec();
    children.extend([0x40, 1, profile, 0xd0]);
    children.extend((data.len() as u16).to_be_bytes());
    children.extend_from_slice(data);
    let mut asset = HEADER.to_vec();
    asset.push(0x86);
    asset.extend((children.len() as u16).to_be_bytes());
    asset.extend(children);
    let mut decoder = LbrDecoder::new();
    for _ in 0..2 {
        if let Ok(frame) = decoder.decode_asset(&asset) {
            check(&frame);
        }
    }
    // The rest but its first byte as a second time samples chunk (ID 0x60, standard form) behind
    // the same grid 1 and quantizer profile and a first time samples chunk of LPC codes alone,
    // twice. That byte's low 4 bits are the original bit rate's high 4 (the header's byte 11),
    // so that it runs from 62,464 to 1,045,504 bit/s in steps of 65,536: with 5 full-band
    // channels, `G3AvgOnlyStartSB` is 21 for the first 2 steps, 24 for the next 2 and 32 on.
    let Some((&rate, data)) = data.split_first() else {
        return;
    };
    let data = &data[..data.len().min(usize::from(u16::MAX) - 26)];
    let mut children = grid.to_vec();
    children.extend([0x40, 1, profile, 0x50, 8]);
    children.extend([0x88; 8]);
    children.push(0xe0);
    children.extend((data.len() as u16).to_be_bytes());
    children.extend_from_slice(data);
    let mut header = HEADER;
    header[11] = 0x10 | (rate & 0x0f);
    let mut asset = header.to_vec();
    asset.push(0x86);
    asset.extend((children.len() as u16).to_be_bytes());
    asset.extend(children);
    let mut decoder = LbrDecoder::new();
    for _ in 0..2 {
        if let Ok(frame) = decoder.decode_asset(&asset) {
            check(&frame);
        }
    }
});
