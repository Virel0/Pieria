//! Decodes any bytes as DTS core frames one after another, a byte on after each error, as a
//! raw stream gives them, then the frame the data starts with twice over, so that the second
//! runs on the first's filter and ADPCM history, and twice more with its `HFLAG` turned over,
//! so that prediction takes the other path. The core has no CRC a decoder tests, so inputs
//! reach the subframes without help. Nothing panics, a frame that decodes takes some of the
//! data and no more, and every frame holds 32 finite samples per block for each of its
//! channels.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_dts::{Decoder, Frame, Options};

/// Checks what every frame promises.
fn check(frame: &Frame) {
    let audio = frame.audio;
    assert_eq!(usize::from(audio.channels), frame.layout.channels());
    assert_eq!(frame.locations, frame.layout.mask());
    assert!(audio.len.is_multiple_of(32) && (6 * 32..=128 * 32).contains(&audio.len));
    for c in 0..usize::from(audio.channels) {
        let samples = audio.channel(c).unwrap();
        assert_eq!(samples.len(), audio.len);
        // Subband samples stay under 25 times the largest scale factor (8317638), times 1.44
        // for an adjustment, or 2^23 where predicted, or 89/16 of it where vector-quantized;
        // then times 40 for joint intensity and 4 for sum and difference; the filter bank and
        // a range gain of at most 40 keep it far below this.
        assert!(samples.iter().all(|s| s.is_finite() && s.abs() < 1e12));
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

fuzz_target!(|data: &[u8]| {
    let options = Options {
        dynamic_range: f32::from(data.last().copied().unwrap_or(0)) / 64.0,
    };
    frames(data, options);
    if let Ok(core) = pieria_headers::dts::parse_core(data)
        && core.size <= data.len()
    {
        let mut twice = data[..core.size].to_vec();
        twice.extend_from_slice(&data[..core.size]);
        frames(&twice, options);
        // HFLAG is bit 87 of a core frame.
        if core.size > 10 {
            twice[10] ^= 1;
            twice[core.size + 10] ^= 1;
            frames(&twice, options);
        }
    }
});
