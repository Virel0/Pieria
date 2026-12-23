//! Decodes any bytes as a DTS-HD lossless (XLL) frame, as they are and again with the CRC
//! words of its headers and navigation index made right, so that inputs reach the band data,
//! prediction and downmixes past the checks a random header fails; each time without a core
//! and with a silent one for the channels coded over it. Then decodes the bytes as DTS frames
//! that may hold lossless data. Nothing panics, and a decoded frame holds whole channels within
//! its width.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_dts::{Core, Lossless, LosslessFrame, lossless_data};

/// Annex B's CRC-CCITT, as the decoder checks it.
fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0xFFFF, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) << 8), |c, _| {
            if c & 0x8000 != 0 {
                (c << 1) ^ 0x1021
            } else {
                c << 1
            }
        })
    })
}

/// The `n` bits of `data` from bit `at`, most significant first; zeros past the end.
fn bits(data: &[u8], at: usize, n: usize) -> usize {
    (at..at + n).fold(0, |v, i| {
        let bit = data.get(i / 8).map_or(0, |b| (b >> (7 - i % 8)) & 1);
        (v << 1) | usize::from(bit)
    })
}

/// Writes the CRC of `data[from..to - 2]` into its last two bytes, if they're there.
fn seal(data: &mut [u8], from: usize, to: usize) {
    if from + 2 <= to && to <= data.len() {
        let crc = crc16(&data[from..to - 2]);
        data[to - 2..to].copy_from_slice(&crc.to_be_bytes());
    }
}

/// Makes the CRC words of a frame's common header, channel set headers and navigation index
/// right (8.3, 8.4.2), where the sizes the frame gives lie within it.
fn repair(data: &mut [u8]) {
    let header = bits(data, 36, 8) + 1;
    let frame_bits = bits(data, 44, 5) + 1;
    let at = 49 + frame_bits;
    let sets = bits(data, at, 4) + 1;
    let segments = 1 << bits(data, at + 4, 4);
    let size_bits = bits(data, at + 12, 5) + 1;
    seal(data, 4, header);
    let mut pos = header;
    for _ in 0..sets {
        let size = bits(data, pos * 8, 10) + 1;
        seal(data, pos, pos + size);
        pos += size;
    }
    let navi = (segments * sets * size_bits).div_ceil(8) + 2;
    seal(data, pos, pos + navi);
}

/// Checks what a decoded frame promises.
fn check(frame: &LosslessFrame) {
    let audio = frame.audio;
    assert_eq!(audio.channels as u32, frame.speakers.count_ones());
    assert_eq!(audio.samples.len(), usize::from(audio.channels) * audio.len);
    let bits = u32::from(audio.bits_per_sample);
    assert!((1..=24).contains(&bits));
    let limit = 1i64 << (bits - 1);
    assert!(
        audio
            .samples
            .iter()
            .all(|&s| (-limit..limit).contains(&i64::from(s)))
    );
}

/// Decodes `data` without a core and with a silent one.
fn decode(decoder: &mut Lossless, data: &[u8], silence: &[i32]) {
    for one_to_one in [true, false] {
        if let Ok(frame) = decoder.decode(data, one_to_one, None) {
            check(&frame);
        }
    }
    let core = Core {
        mask: 0xFFFF_FFFF,
        len: 4096,
        samples: silence,
    };
    if let Ok(frame) = decoder.decode(data, true, Some(core)) {
        check(&frame);
    }
}

fuzz_target!(|data: &[u8]| {
    let mut decoder = Lossless::default();
    let silence = vec![0i32; 32 * 4096];
    decode(&mut decoder, data, &silence);
    if data.len() > 8 {
        let mut fixed = data.to_vec();
        fixed[..4].copy_from_slice(&0x41A2_9547u32.to_be_bytes());
        repair(&mut fixed);
        decode(&mut decoder, &fixed, &silence);
    }
    for mut buffer in [
        pieria_dts::LosslessBuffer::default(),
        pieria_dts::LosslessBuffer::after_seek(),
    ] {
        let mut rest = data;
        for _ in 0..64 {
            let Ok(Some(packet)) = buffer.push(rest) else {
                break;
            };
            assert!(packet.size > 0 && packet.size <= rest.len());
            if let Some(frame) = packet.xll {
                assert!(frame.len() <= 64 * 1024);
                decode(&mut decoder, frame, &silence);
            }
            rest = &rest[packet.size..];
        }
    }
    if let Ok(Some(found)) = lossless_data(data) {
        assert!(found.size <= data.len() && found.xll.len() <= found.size);
        decode(&mut decoder, found.xll, &silence);
    }
});
