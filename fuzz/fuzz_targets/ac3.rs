//! Decodes any bytes as AC-3: as frames one after another, a byte on after each error, as a
//! raw stream gives them; and the frame they start with, its CRCs first made right, so that
//! inputs reach the audio blocks rather than stopping at a CRC. Nothing panics, a frame that
//! decodes takes some of the data and no more, and every block holds 1536 finite samples for
//! each of its layout's channels.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_ac3::{Decoder, Frame, Options};
use pieria_headers::ac3::{SyncFrame, parse_syncframe};

/// Checks what every frame promises.
fn check(frame: &Frame) {
    let audio = frame.audio;
    assert_eq!(usize::from(audio.channels), frame.layout.channels());
    assert_eq!(audio.len, 1536);
    for c in 0..usize::from(audio.channels) {
        let samples = audio.channel(c).unwrap();
        assert_eq!(samples.len(), 1536);
        // Coefficients are below 8 · 256 (coupling) times a gain of at most 256 (heavy
        // compression), and a transform sums 256 of them.
        assert!(samples.iter().all(|s| s.is_finite() && s.abs() < 1e10));
    }
    assert!(audio.channel(usize::from(audio.channels)).is_none());
}

/// Decodes frames from each byte of `data` on, up to 64 starts.
fn frames(data: &[u8], options: Options) {
    let mut decoder = Decoder::new(options);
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
}

/// The CRC of ETSI TS 102 366, 6.10.1.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Makes both CRCs of `frame` right: `crc2` ends the frame; `crc1` starts its first 5/8 and is
/// found by solving the CRC's linear equations over GF(2).
fn fix_crcs(frame: &mut [u8]) {
    let size = frame.len();
    let split = 2 * (((size / 2) >> 1) + ((size / 2) >> 3));
    let crc2 = crc16(&frame[split..size - 2]);
    frame[size - 2..].copy_from_slice(&crc2.to_be_bytes());
    frame[2..4].fill(0);
    let mut want = crc16(&frame[2..split]);
    let mut probe = vec![0u8; split - 2];
    let mut rows: Vec<(u16, u16)> = (0..16)
        .map(|i| {
            probe[..2].copy_from_slice(&(1u16 << i).to_be_bytes());
            (crc16(&probe), 1u16 << i)
        })
        .collect();
    let mut solution = 0u16;
    for b in (0..16).rev() {
        let Some(p) = rows.iter().position(|&(e, _)| e >> b & 1 == 1) else {
            continue;
        };
        let pivot = rows.remove(p);
        for row in &mut rows {
            if row.0 >> b & 1 == 1 {
                *row = (row.0 ^ pivot.0, row.1 ^ pivot.1);
            }
        }
        if want >> b & 1 == 1 {
            want ^= pivot.0;
            solution ^= pivot.1;
        }
    }
    frame[2..4].copy_from_slice(&solution.to_be_bytes());
}

fuzz_target!(|data: &[u8]| {
    let options = Options {
        dynamic_range: f32::from(data.last().copied().unwrap_or(0)) / 64.0,
        heavy_compression: data.len() % 2 == 1,
        dither: !data.len().is_multiple_of(3),
    };
    frames(data, options);
    if let Ok(SyncFrame::Ac3(header)) = parse_syncframe(data)
        && let Some(bytes) = data.get(..header.size)
    {
        let mut frame = bytes.to_vec();
        fix_crcs(&mut frame);
        // Twice, so the second overlaps the first.
        frame.extend_from_slice(&frame.clone());
        frames(&frame, options);
    }
});
