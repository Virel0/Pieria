//! Decodes any bytes as DTS core frames one after another, a byte on after each error, as a
//! raw stream gives them, then the frame the data starts with twice over, so that the second
//! runs on the first's filter and ADPCM history, and twice more with its `HFLAG` turned over,
//! so that prediction takes the other path. The core has no CRC a decoder tests, so inputs
//! reach the subframes without help. Nothing panics, a frame that decodes takes some of the
//! data and no more, and every frame holds 32 finite samples per block for each of its
//! channels, or 64 where X96 doubles the rate, each channel feeding a speaker of its own.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_dts::{Decoder, Frame, Options};

/// Checks what every frame promises.
fn check(frame: &Frame) {
    let audio = frame.audio;
    let channels = usize::from(audio.channels);
    // The core's channels first, as its layout gives them, then any an extension adds, each
    // feeding a speaker of its own.
    assert_eq!(channels, frame.speakers.len());
    assert!(channels >= frame.layout.channels());
    assert_eq!(frame.locations, frame.layout.mask());
    let mut speakers = 0u32;
    for &s in frame.speakers {
        assert!(s.count_ones() == 1 && speakers & s == 0);
        speakers |= s;
    }
    // 32 samples a block at the core's rate, or 64 at twice it, where X96 doubles it.
    let wide = audio.sample_rate == 2 * frame.core.sample_rate;
    assert!(wide || audio.sample_rate == frame.core.sample_rate);
    let block = if wide { 64 } else { 32 };
    assert!(audio.len.is_multiple_of(block) && (6 * block..=128 * block).contains(&audio.len));
    // Subband samples stay under 25 times the largest scale factor (8317638), times 1.44 for an
    // adjustment, or 2^23 where predicted, or 89/16 of it where vector-quantized; then times 40
    // for joint intensity and 4 for sum and difference; the filter bank and a range gain of at
    // most 40 keep the core far below the first bound; XBR's residuals, under the largest scale
    // factor each, add little to it. XCH alone adds a channel as bounded and
    // takes it from the surrounds at −3 dB, at most doubling them. XXCH's embedded downmix,
    // undone, scales the channels before it up by as much as 100 for each of up to four sets,
    // and X96 adds its residual: the third bound.
    let xch = frame.core.extension == Some(0) && !frame.substream;
    let bound = if channels == frame.layout.channels() && !wide {
        1e12
    } else if xch && !wide {
        2e12
    } else {
        1e22
    };
    for c in 0..channels {
        let samples = audio.channel(c).unwrap();
        assert_eq!(samples.len(), audio.len);
        assert!(samples.iter().all(|s| s.is_finite() && s.abs() < bound));
    }
    assert!(audio.channel(channels).is_none());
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
