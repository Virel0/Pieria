//! Decodes any bytes as DTS core frames in fixed point one after another, a byte on after each
//! error, so that each frame runs on the filter, LFE and ADPCM history of the one before; where
//! a frame holds lossless data, its core is handed to the lossless decoder. Nothing panics, and
//! every frame holds whole 24-bit channels of 32 samples a block for the speakers it names, or
//! 64 at twice the core's rate under lossless audio at 96 kHz: the core's, and those its XCH or
//! XXCH sets add.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_dts::{Core, FixedDecoder, FixedFrame, Lossless, lossless_data};

/// Checks what every frame promises.
fn check(frame: &FixedFrame) {
    let channels = frame.speakers.count_ones() as usize;
    // Five primary channels and LFE, then XCH's one or up to four XXCH sets of two.
    assert!((1..=14).contains(&channels));
    let blocks = |size: usize| {
        frame.len.is_multiple_of(size) && (6 * size..=128 * size).contains(&frame.len)
    };
    assert!(blocks(32) || blocks(64));
    assert_eq!(frame.samples.len(), channels * frame.len);
    let limit = 1i32 << 23;
    assert!(frame.samples.iter().all(|s| (-limit..limit).contains(s)));
}

fuzz_target!(|data: &[u8]| {
    let mut fixed = FixedDecoder::default();
    let mut lossless = Lossless::default();
    let mut at = 0;
    for _ in 0..64 {
        let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) else {
            break;
        };
        let Ok(frame) = fixed.decode(rest) else {
            at += 1;
            continue;
        };
        check(&frame);
        let core = Core {
            mask: frame.speakers,
            len: frame.len,
            samples: frame.samples,
        };
        if let Ok(Some(found)) = lossless_data(rest)
            && let Ok(decoded) = lossless.decode(found.xll, true, Some(core))
        {
            let audio = decoded.audio;
            assert_eq!(audio.samples.len(), usize::from(audio.channels) * audio.len);
        }
        let size = pieria_headers::dts::parse_core(rest).map_or(1, |c| c.size.max(1));
        at += size;
    }
});
